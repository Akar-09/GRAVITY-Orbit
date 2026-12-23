use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::cleanup::safety_policy::{classify_scanned_tree_path, SafetyPolicyContext};
use crate::domain::error::{AppError, AppResult};
use crate::domain::explorer::{
    BreadcrumbSegment, CategoryBreakdownItem, ExplorerItemKind, ExplorerItemRow,
    ExplorerListingRequest, ExplorerListingResponse, ExplorerSortField, LargestFileItem,
    LargestFilesRequest, LargestFilesResponse, LargestFilesScope, ScannedFileGroup,
    ScannedSafetyHint, SortDirection, TreemapTile,
};
use crate::domain::file_category::{
    classify_file_name, extract_lowercase_extension, CategoryStats, FileCategory,
    ALL_FILE_CATEGORIES, FILE_CATEGORY_COUNT,
};
use crate::domain::scan::{RootEntryKind, RootEntrySummary, SkipReason};
use crate::platform::SafetyEnvironmentSnapshot;

pub const MAX_DIRECT_FILES_PER_DIR: usize = 200;
pub const MAX_SKIPPED_CHILDREN_PER_DIR: usize = 32;
pub const MAX_TREEMAP_TILES: usize = 40;
pub const TREE_BINARY_FORMAT_VERSION: i64 = 1;
pub const MAX_CACHED_TREES: usize = 3;
pub const MAX_DECOMPRESSED_TREE_BYTES: usize = 128 * 1024 * 1024;

const BINARY_MAGIC: &[u8; 8] = b"GRVTREE\x01";
const COMPRESSED_BINARY_MAGIC: &[u8; 8] = b"GRVTRZ\x01\x00";
const MAX_DECODED_DIRS: usize = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeBlobEncoding {
    RawV1,
    ZlibV1,
}

impl TreeBlobEncoding {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::RawV1 => "raw_v1",
            Self::ZlibV1 => "zlib_v1",
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncodedTreeBlob {
    pub encoding: TreeBlobEncoding,
    pub uncompressed_bytes: usize,
    pub bytes: Vec<u8>,
}
const MAX_DECODED_FILES_PER_DIR: usize = 10_000;
const MAX_DECODED_SKIPPED_PER_DIR: usize = 1_024;
const MAX_DECODED_STRING_BYTES: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectFileRecord {
    pub name: String,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub category: FileCategory,
}

impl Ord for DirectFileRecord {
    fn cmp(&self, other: &Self) -> Ordering {
        self.allocated_bytes
            .cmp(&other.allocated_bytes)
            .then_with(|| self.logical_bytes.cmp(&other.logical_bytes))
            .then_with(|| other.name.cmp(&self.name))
    }
}

impl PartialOrd for DirectFileRecord {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedChildRecord {
    pub name: String,
    pub reason: SkipReason,
}

#[derive(Debug)]
pub struct DirectFileCollector {
    cap: usize,
    heap: BinaryHeap<Reverse<DirectFileRecord>>,
    pub omitted_files_count: u64,
    pub omitted_allocated_bytes: u64,
    pub omitted_logical_bytes: u64,
    pub omitted_category_stats: [CategoryStats; FILE_CATEGORY_COUNT],
}

impl DirectFileCollector {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            heap: BinaryHeap::new(),
            omitted_files_count: 0,
            omitted_allocated_bytes: 0,
            omitted_logical_bytes: 0,
            omitted_category_stats: [CategoryStats::default(); FILE_CATEGORY_COUNT],
        }
    }

    pub fn record_file(
        &mut self,
        name: String,
        allocated_bytes: u64,
        logical_bytes: u64,
    ) -> FileCategory {
        self.record_file_cow(Cow::Owned(name), allocated_bytes, logical_bytes)
    }

    pub fn record_file_cow(
        &mut self,
        name: Cow<'_, str>,
        allocated_bytes: u64,
        logical_bytes: u64,
    ) -> FileCategory {
        let category = classify_file_name(name.as_ref());

        if self.heap.len() < self.cap {
            self.heap.push(Reverse(DirectFileRecord {
                name: name.into_owned(),
                allocated_bytes,
                logical_bytes,
                category,
            }));
            return category;
        }

        let replace_smallest = self
            .heap
            .peek()
            .map(|smallest| {
                allocated_bytes
                    .cmp(&smallest.0.allocated_bytes)
                    .then_with(|| logical_bytes.cmp(&smallest.0.logical_bytes))
                    .then_with(|| smallest.0.name.as_str().cmp(name.as_ref()))
                    == Ordering::Greater
            })
            .unwrap_or(false);

        if replace_smallest {
            if let Some(Reverse(evicted)) = self.heap.pop() {
                self.add_omitted(&evicted);
            }
            self.heap.push(Reverse(DirectFileRecord {
                name: name.into_owned(),
                allocated_bytes,
                logical_bytes,
                category,
            }));
        } else {
            self.add_omitted_raw(allocated_bytes, logical_bytes, category);
        }

        category
    }

    fn add_omitted(&mut self, file: &DirectFileRecord) {
        self.add_omitted_raw(file.allocated_bytes, file.logical_bytes, file.category);
    }

    fn add_omitted_raw(
        &mut self,
        allocated_bytes: u64,
        logical_bytes: u64,
        category: FileCategory,
    ) {
        self.omitted_files_count = self.omitted_files_count.saturating_add(1);
        self.omitted_allocated_bytes = self.omitted_allocated_bytes.saturating_add(allocated_bytes);
        self.omitted_logical_bytes = self.omitted_logical_bytes.saturating_add(logical_bytes);
        self.omitted_category_stats[category.as_index()].add_file(allocated_bytes, logical_bytes);
    }

    pub fn into_sorted_files(self) -> Vec<DirectFileRecord> {
        let mut files: Vec<DirectFileRecord> = self.heap.into_iter().map(|r| r.0).collect();
        files.sort_by(|a, b| {
            b.allocated_bytes
                .cmp(&a.allocated_bytes)
                .then_with(|| b.logical_bytes.cmp(&a.logical_bytes))
                .then_with(|| a.name.cmp(&b.name))
        });
        files
    }
}

#[derive(Debug)]
pub struct PartialDirRecord {
    pub dir_id: u32,
    pub parent_id: Option<u32>,
    pub depth: u32,
    pub name: String,
    pub unreadable_reason: Option<SkipReason>,
    pub vanished: bool,
    pub direct_files_count: u64,
    pub direct_allocated_bytes: u64,
    pub direct_logical_bytes: u64,
    pub direct_skipped_count: u64,
    pub direct_category_stats: [CategoryStats; FILE_CATEGORY_COUNT],
    pub file_collector: DirectFileCollector,
    pub skipped_children: Vec<SkippedChildRecord>,
}

impl PartialDirRecord {
    pub fn new(dir_id: u32, parent_id: Option<u32>, depth: u32, name: String) -> Self {
        Self {
            dir_id,
            parent_id,
            depth,
            name,
            unreadable_reason: None,
            vanished: false,
            direct_files_count: 0,
            direct_allocated_bytes: 0,
            direct_logical_bytes: 0,
            direct_skipped_count: 0,
            direct_category_stats: [CategoryStats::default(); FILE_CATEGORY_COUNT],
            file_collector: DirectFileCollector::new(MAX_DIRECT_FILES_PER_DIR),
            skipped_children: Vec::new(),
        }
    }

    pub fn add_regular_file(&mut self, name: String, allocated_bytes: u64, logical_bytes: u64) {
        self.add_regular_file_cow(Cow::Owned(name), allocated_bytes, logical_bytes);
    }

    pub fn add_regular_file_cow(
        &mut self,
        name: Cow<'_, str>,
        allocated_bytes: u64,
        logical_bytes: u64,
    ) {
        self.direct_files_count = self.direct_files_count.saturating_add(1);
        self.direct_allocated_bytes = self.direct_allocated_bytes.saturating_add(allocated_bytes);
        self.direct_logical_bytes = self.direct_logical_bytes.saturating_add(logical_bytes);
        let category = self
            .file_collector
            .record_file_cow(name, allocated_bytes, logical_bytes);
        self.direct_category_stats[category.as_index()].add_file(allocated_bytes, logical_bytes);
    }

    pub fn add_skipped_child(&mut self, name: String, reason: SkipReason) {
        self.add_skipped_child_cow(Cow::Owned(name), reason);
    }

    pub fn add_skipped_child_cow(&mut self, name: Cow<'_, str>, reason: SkipReason) {
        self.direct_skipped_count = self.direct_skipped_count.saturating_add(1);
        if self.skipped_children.len() < MAX_SKIPPED_CHILDREN_PER_DIR {
            self.skipped_children.push(SkippedChildRecord {
                name: name.into_owned(),
                reason,
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirNode {
    pub dir_id: u32,
    pub parent_id: Option<u32>,
    pub depth: u32,
    pub name: String,
    pub unreadable_reason: Option<SkipReason>,
    pub vanished: bool,
    pub child_dir_ids: Vec<u32>,
    pub direct_files: Vec<DirectFileRecord>,
    pub skipped_children: Vec<SkippedChildRecord>,
    pub direct_skipped_count: u64,
    pub omitted_files_count: u64,
    pub omitted_allocated_bytes: u64,
    pub omitted_logical_bytes: u64,
    pub omitted_category_stats: [CategoryStats; FILE_CATEGORY_COUNT],
    pub subtree_allocated_bytes: u64,
    pub subtree_logical_bytes: u64,
    pub subtree_files_count: u64,
    pub subtree_folders_count: u64,
    pub subtree_skipped_count: u64,
    pub subtree_category_stats: [CategoryStats; FILE_CATEGORY_COUNT],
}

impl DirNode {
    pub const fn is_traversable(&self) -> bool {
        self.unreadable_reason.is_none() && !self.vanished
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanTreeIndex {
    pub scan_id: String,
    pub volume_id: String,
    pub mount_point: String,
    pub dirs: Vec<DirNode>,
}

impl ScanTreeIndex {
    pub fn from_partial_records(
        scan_id: String,
        volume_id: String,
        mount_point: String,
        total_allocated_ids: usize,
        partial_records: Vec<PartialDirRecord>,
    ) -> Self {
        let count = total_allocated_ids.max(1);
        let mut slots: Vec<Option<DirNode>> = vec![None; count];

        for rec in partial_records {
            let idx = rec.dir_id as usize;
            if idx >= count {
                continue;
            }
            let omitted_files_count = rec.file_collector.omitted_files_count;
            let omitted_allocated_bytes = rec.file_collector.omitted_allocated_bytes;
            let omitted_logical_bytes = rec.file_collector.omitted_logical_bytes;
            let omitted_category_stats = rec.file_collector.omitted_category_stats;
            let direct_files = rec.file_collector.into_sorted_files();

            slots[idx] = Some(DirNode {
                dir_id: rec.dir_id,
                parent_id: rec.parent_id,
                depth: rec.depth,
                name: rec.name,
                unreadable_reason: rec.unreadable_reason,
                vanished: rec.vanished,
                child_dir_ids: Vec::new(),
                direct_files,
                skipped_children: rec.skipped_children,
                direct_skipped_count: rec.direct_skipped_count,
                omitted_files_count,
                omitted_allocated_bytes,
                omitted_logical_bytes,
                omitted_category_stats,
                subtree_allocated_bytes: rec.direct_allocated_bytes,
                subtree_logical_bytes: rec.direct_logical_bytes,
                subtree_files_count: rec.direct_files_count,
                subtree_folders_count: 0,
                subtree_skipped_count: rec.direct_skipped_count,
                subtree_category_stats: rec.direct_category_stats,
            });
        }

        // Fill any unvisited slots (e.g., if a queued child was never popped) as vanished placeholders
        let mut dirs: Vec<DirNode> = slots
            .into_iter()
            .enumerate()
            .map(|(idx, opt)| {
                opt.unwrap_or_else(|| DirNode {
                    dir_id: idx as u32,
                    parent_id: if idx == 0 { None } else { Some(0) },
                    depth: u32::from(idx > 0),
                    name: if idx == 0 {
                        mount_point.clone()
                    } else {
                        String::new()
                    },
                    unreadable_reason: None,
                    vanished: idx > 0,
                    child_dir_ids: Vec::new(),
                    direct_files: Vec::new(),
                    skipped_children: Vec::new(),
                    direct_skipped_count: 0,
                    omitted_files_count: 0,
                    omitted_allocated_bytes: 0,
                    omitted_logical_bytes: 0,
                    omitted_category_stats: [CategoryStats::default(); FILE_CATEGORY_COUNT],
                    subtree_allocated_bytes: 0,
                    subtree_logical_bytes: 0,
                    subtree_files_count: 0,
                    subtree_folders_count: 0,
                    subtree_skipped_count: 0,
                    subtree_category_stats: [CategoryStats::default(); FILE_CATEGORY_COUNT],
                })
            })
            .collect();

        // Attach child_dir_ids to parents
        for child_idx in 1..dirs.len() {
            if dirs[child_idx].vanished {
                continue;
            }
            if let Some(parent_id) = dirs[child_idx].parent_id {
                let p_idx = parent_id as usize;
                if p_idx < dirs.len() && p_idx != child_idx {
                    dirs[p_idx].child_dir_ids.push(child_idx as u32);
                }
            }
        }

        // Sort indices by descending depth for exact single-pass bottom-up rollup
        let mut order: Vec<usize> = (1..dirs.len()).collect();
        order.sort_by(|&a, &b| dirs[b].depth.cmp(&dirs[a].depth));

        for child_idx in order {
            if dirs[child_idx].vanished {
                continue;
            }
            let Some(parent_id) = dirs[child_idx].parent_id else {
                continue;
            };
            let p_idx = parent_id as usize;
            if p_idx >= dirs.len() || p_idx == child_idx {
                continue;
            }

            if dirs[child_idx].unreadable_reason.is_some() {
                // Unreadable child directory (e.g. AccessDenied on System Volume Information):
                // counts toward parent's skipped count AND folder count (since parent enumerated
                // the directory entry before trying to open it), without fake 0-byte traversal.
                dirs[p_idx].subtree_folders_count =
                    dirs[p_idx].subtree_folders_count.saturating_add(1);
                dirs[p_idx].subtree_skipped_count =
                    dirs[p_idx].subtree_skipped_count.saturating_add(1);
                continue;
            }

            let c_alloc = dirs[child_idx].subtree_allocated_bytes;
            let c_logic = dirs[child_idx].subtree_logical_bytes;
            let c_files = dirs[child_idx].subtree_files_count;
            let c_folders = dirs[child_idx].subtree_folders_count.saturating_add(1);
            let c_skipped = dirs[child_idx].subtree_skipped_count;
            let c_cats = dirs[child_idx].subtree_category_stats;

            let parent = &mut dirs[p_idx];
            parent.subtree_allocated_bytes = parent.subtree_allocated_bytes.saturating_add(c_alloc);
            parent.subtree_logical_bytes = parent.subtree_logical_bytes.saturating_add(c_logic);
            parent.subtree_files_count = parent.subtree_files_count.saturating_add(c_files);
            parent.subtree_folders_count = parent.subtree_folders_count.saturating_add(c_folders);
            parent.subtree_skipped_count = parent.subtree_skipped_count.saturating_add(c_skipped);
            for (cat_idx, cat_val) in c_cats.into_iter().enumerate() {
                parent.subtree_category_stats[cat_idx].add_stats(cat_val);
            }
        }

        Self {
            scan_id,
            volume_id,
            mount_point,
            dirs,
        }
    }

    /// Produces the top root-level entries for `ScanSummary.top_entries` (`<= max_entries`).
    pub fn top_root_entries(&self, max_entries: usize) -> Vec<RootEntrySummary> {
        let Some(root) = self.dirs.first() else {
            return Vec::new();
        };

        let mut entries: Vec<RootEntrySummary> = Vec::new();

        for &child_id in &root.child_dir_ids {
            let Some(child) = self.dirs.get(child_id as usize) else {
                continue;
            };
            if !child.is_traversable() {
                continue;
            }
            entries.push(RootEntrySummary {
                name: child.name.clone(),
                relative_path: child.name.clone(),
                kind: RootEntryKind::Directory,
                allocated_bytes: child.subtree_allocated_bytes,
                logical_bytes: child.subtree_logical_bytes,
                files_count: child.subtree_files_count,
                folders_count: child.subtree_folders_count.saturating_add(1),
                skipped_count: child.subtree_skipped_count,
            });
        }

        for file in &root.direct_files {
            entries.push(RootEntrySummary {
                name: file.name.clone(),
                relative_path: file.name.clone(),
                kind: RootEntryKind::File,
                allocated_bytes: file.allocated_bytes,
                logical_bytes: file.logical_bytes,
                files_count: 1,
                folders_count: 0,
                skipped_count: 0,
            });
        }

        entries.sort_by(|a, b| {
            b.allocated_bytes
                .cmp(&a.allocated_bytes)
                .then_with(|| b.logical_bytes.cmp(&a.logical_bytes))
                .then_with(|| a.name.cmp(&b.name))
        });
        entries.truncate(max_entries);
        entries
    }

    fn resolve_target_dir_id(&self, req: &ExplorerListingRequest) -> AppResult<u32> {
        if let Some(id) = req.dir_id {
            let Some(node) = self.dirs.get(id as usize) else {
                return Err(AppError::ExplorerNodeNotFound(id));
            };
            if !node.is_traversable() {
                return Err(AppError::ExplorerNodeNotFound(id));
            }
            return Ok(id);
        }

        if let Some(root_name) = req.focus_root_entry_name.as_deref() {
            if !root_name.is_empty() {
                if let Some(root) = self.dirs.first() {
                    for &child_id in &root.child_dir_ids {
                        if let Some(child) = self.dirs.get(child_id as usize) {
                            if child.is_traversable() && child.name == root_name {
                                return Ok(child_id);
                            }
                        }
                    }
                }
            }
        }

        Ok(0)
    }

    fn build_breadcrumbs(&self, target_dir_id: u32) -> (Vec<BreadcrumbSegment>, String) {
        let mut chain: Vec<BreadcrumbSegment> = Vec::new();
        let mut cursor = Some(target_dir_id);
        let mut safety = 0usize;

        while let Some(id) = cursor {
            if safety > self.dirs.len() {
                break;
            }
            safety += 1;
            let Some(node) = self.dirs.get(id as usize) else {
                break;
            };
            let display_name = if id == 0 {
                self.mount_point.clone()
            } else {
                node.name.clone()
            };
            chain.push(BreadcrumbSegment {
                dir_id: id,
                name: display_name,
            });
            cursor = if id == 0 { None } else { node.parent_id };
        }

        chain.reverse();

        let is_posix = crate::domain::platform::is_posix_rooted_str(&self.mount_point);
        let sep = if is_posix { '/' } else { '\\' };
        let mut full_path = if is_posix {
            if self.mount_point == "/" {
                "/".to_string()
            } else {
                self.mount_point.trim_end_matches('/').to_string()
            }
        } else {
            let mut m = self.mount_point.clone();
            if !m.ends_with('\\') && !m.ends_with('/') {
                m.push('\\');
            }
            m
        };
        for (idx, seg) in chain.iter().enumerate() {
            if idx == 0 {
                continue;
            }
            if !full_path.ends_with(sep) {
                full_path.push(sep);
            }
            full_path.push_str(&seg.name);
        }

        (chain, full_path)
    }

    pub fn tree_has_windows_root_dir(&self) -> bool {
        let Some(root) = self.dirs.first() else {
            return false;
        };
        root.child_dir_ids.iter().any(|&cid| {
            self.dirs
                .get(cid as usize)
                .is_some_and(|d| !d.vanished && d.name.eq_ignore_ascii_case("Windows"))
        })
    }

    /// Looks up the exact scanned subtree allocated bytes for a verified directory path relative
    /// to this scan tree's mount point. Returns `None` if any segment is missing or unreadable.
    pub fn lookup_dir_allocated_bytes(
        &self,
        rel_segments: &[&str],
        case_insensitive: bool,
    ) -> Option<u64> {
        if rel_segments.is_empty() {
            return None;
        }
        let mut cur_id = 0usize;
        for &seg in rel_segments {
            let cur = self.dirs.get(cur_id)?;
            if !cur.is_traversable() {
                return None;
            }
            let next_id = cur.child_dir_ids.iter().copied().find(|&cid| {
                self.dirs.get(cid as usize).is_some_and(|child| {
                    child.is_traversable()
                        && if case_insensitive {
                            child.name.eq_ignore_ascii_case(seg)
                        } else {
                            child.name == seg
                        }
                })
            })?;
            cur_id = next_id as usize;
        }
        let target = self.dirs.get(cur_id)?;
        if target.is_traversable() {
            Some(target.subtree_allocated_bytes)
        } else {
            None
        }
    }

    pub fn query_listing(
        &self,
        req: &ExplorerListingRequest,
    ) -> AppResult<ExplorerListingResponse> {
        let default_env = SafetyEnvironmentSnapshot::default();
        let mount_path = Path::new(&self.mount_point);
        let empty = Path::new("");
        let default_ctx = SafetyPolicyContext {
            expected_volume_id: &self.volume_id,
            mount_root: mount_path,
            app_local_data_dir: empty,
            active_quarantine_root: empty,
            default_quarantine_root: empty,
            env: &default_env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: self.tree_has_windows_root_dir(),
        };
        self.query_listing_with_policy(req, &default_ctx)
    }

    pub fn query_listing_with_policy(
        &self,
        req: &ExplorerListingRequest,
        policy_ctx: &SafetyPolicyContext<'_>,
    ) -> AppResult<ExplorerListingResponse> {
        let target_dir_id = self.resolve_target_dir_id(req)?;
        let dir = self
            .dirs
            .get(target_dir_id as usize)
            .ok_or(AppError::ExplorerNodeNotFound(target_dir_id))?;

        let (breadcrumbs, current_path) = self.build_breadcrumbs(target_dir_id);
        let active_cat = req.category_filter;

        let mut category_breakdown: Vec<CategoryBreakdownItem> = ALL_FILE_CATEGORIES
            .into_iter()
            .filter_map(|cat| {
                let stats = dir.subtree_category_stats[cat.as_index()];
                if stats.files_count == 0 {
                    None
                } else {
                    Some(CategoryBreakdownItem {
                        category: cat,
                        allocated_bytes: stats.allocated_bytes,
                        logical_bytes: stats.logical_bytes,
                        files_count: stats.files_count,
                    })
                }
            })
            .collect();

        category_breakdown.sort_by(|a, b| {
            b.allocated_bytes
                .cmp(&a.allocated_bytes)
                .then_with(|| b.files_count.cmp(&a.files_count))
                .then_with(|| (a.category as u8).cmp(&(b.category as u8)))
        });

        let (filtered_allocated_bytes, filtered_logical_bytes, filtered_files_count) =
            if let Some(cat) = active_cat {
                let st = dir.subtree_category_stats[cat.as_index()];
                (st.allocated_bytes, st.logical_bytes, st.files_count)
            } else {
                (
                    dir.subtree_allocated_bytes,
                    dir.subtree_logical_bytes,
                    dir.subtree_files_count,
                )
            };

        let mut measured_rows: Vec<ExplorerItemRow> = Vec::new();
        let mut skipped_rows: Vec<ExplorerItemRow> = Vec::new();

        // 1. Child directories (both traversable and unreadable-skipped)
        for &child_id in &dir.child_dir_ids {
            let Some(child) = self.dirs.get(child_id as usize) else {
                continue;
            };
            if child.vanished {
                continue;
            }
            if let Some(reason) = child.unreadable_reason {
                if active_cat.is_none() {
                    skipped_rows.push(ExplorerItemRow {
                        key: format!("skip-dir:{child_id}"),
                        name: child.name.clone(),
                        kind: ExplorerItemKind::SkippedEntry,
                        dir_id: None,
                        category: None,
                        extension: None,
                        skip_reason: Some(reason),
                        allocated_bytes: None,
                        logical_bytes: None,
                        files_count: 0,
                        folders_count: 0,
                        skipped_count: 1,
                        safety_hint: None,
                    });
                }
                continue;
            }

            let (alloc, logic, files_cnt) = if let Some(cat) = active_cat {
                let st = child.subtree_category_stats[cat.as_index()];
                if st.files_count == 0 {
                    continue;
                }
                (st.allocated_bytes, st.logical_bytes, st.files_count)
            } else {
                (
                    child.subtree_allocated_bytes,
                    child.subtree_logical_bytes,
                    child.subtree_files_count,
                )
            };

            measured_rows.push(ExplorerItemRow {
                key: format!("dir:{child_id}"),
                name: child.name.clone(),
                kind: ExplorerItemKind::Directory,
                dir_id: Some(child_id),
                category: active_cat,
                extension: None,
                skip_reason: None,
                allocated_bytes: Some(alloc),
                logical_bytes: Some(logic),
                files_count: files_cnt,
                folders_count: child.subtree_folders_count,
                skipped_count: child.subtree_skipped_count,
                safety_hint: None,
            });
        }

        // 2. Retained direct files (annotated with central structural safety classification)
        let mount_root_path = Path::new(&self.mount_point);
        for (file_idx, file) in dir.direct_files.iter().enumerate() {
            if let Some(cat) = active_cat {
                if file.category != cat {
                    continue;
                }
            }
            let full_file_path =
                crate::domain::platform::join_child_display_path(&current_path, &file.name);
            let hint =
                classify_scanned_tree_path(Path::new(&full_file_path), mount_root_path, policy_ctx);
            measured_rows.push(ExplorerItemRow {
                key: format!("file:{target_dir_id}:{file_idx}"),
                name: file.name.clone(),
                kind: ExplorerItemKind::File,
                dir_id: None,
                category: Some(file.category),
                extension: extract_lowercase_extension(&file.name),
                skip_reason: None,
                allocated_bytes: Some(file.allocated_bytes),
                logical_bytes: Some(file.logical_bytes),
                files_count: 1,
                folders_count: 0,
                skipped_count: 0,
                safety_hint: Some(hint),
            });
        }

        // 3. Omitted smaller direct files aggregate (if folder exceeded MAX_DIRECT_FILES_PER_DIR)
        let (rem_count, rem_alloc, rem_logic) = if let Some(cat) = active_cat {
            let st = dir.omitted_category_stats[cat.as_index()];
            (st.files_count, st.allocated_bytes, st.logical_bytes)
        } else {
            (
                dir.omitted_files_count,
                dir.omitted_allocated_bytes,
                dir.omitted_logical_bytes,
            )
        };

        if rem_count > 0 {
            let rem_label = if let Some(cat) = active_cat {
                format!("Remaining {} smaller {} files", rem_count, cat.label())
            } else {
                format!("Remaining {} smaller files in this folder", rem_count)
            };
            measured_rows.push(ExplorerItemRow {
                key: format!("rem:{target_dir_id}"),
                name: rem_label,
                kind: ExplorerItemKind::RemainingFilesAggregate,
                dir_id: None,
                category: active_cat,
                extension: None,
                skip_reason: None,
                allocated_bytes: Some(rem_alloc),
                logical_bytes: Some(rem_logic),
                files_count: rem_count,
                folders_count: 0,
                skipped_count: 0,
                safety_hint: None,
            });
        }

        // 4. Skipped reparse / access-denied leaf entries recorded directly inside this directory
        if active_cat.is_none() {
            for (skip_idx, sk) in dir.skipped_children.iter().enumerate() {
                skipped_rows.push(ExplorerItemRow {
                    key: format!("skip-leaf:{target_dir_id}:{skip_idx}"),
                    name: sk.name.clone(),
                    kind: ExplorerItemKind::SkippedEntry,
                    dir_id: None,
                    category: None,
                    extension: None,
                    skip_reason: Some(sk.reason),
                    allocated_bytes: None,
                    logical_bytes: None,
                    files_count: 0,
                    folders_count: 0,
                    skipped_count: 1,
                    safety_hint: None,
                });
            }
            let omitted_direct_skipped = dir
                .direct_skipped_count
                .saturating_sub(dir.skipped_children.len() as u64);
            if omitted_direct_skipped > 0 {
                skipped_rows.push(ExplorerItemRow {
                    key: format!("skip-omitted:{target_dir_id}"),
                    name: format!(
                        "Additional {} skipped entries in this folder",
                        omitted_direct_skipped
                    ),
                    kind: ExplorerItemKind::SkippedEntry,
                    dir_id: None,
                    category: None,
                    extension: None,
                    skip_reason: None,
                    allocated_bytes: None,
                    logical_bytes: None,
                    files_count: 0,
                    folders_count: 0,
                    skipped_count: omitted_direct_skipped,
                    safety_hint: None,
                });
            }
        }

        // Build treemap tiles from measured items ranked descending by Estimated on-disk size
        let mut by_size_desc = measured_rows.clone();
        by_size_desc.sort_by(|a, b| {
            b.allocated_bytes
                .unwrap_or(0)
                .cmp(&a.allocated_bytes.unwrap_or(0))
                .then_with(|| {
                    b.logical_bytes
                        .unwrap_or(0)
                        .cmp(&a.logical_bytes.unwrap_or(0))
                })
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let mut treemap_tiles: Vec<TreemapTile> = Vec::new();
        let non_zero: Vec<&ExplorerItemRow> = by_size_desc
            .iter()
            .filter(|r| r.allocated_bytes.unwrap_or(0) > 0)
            .collect();

        if non_zero.len() <= MAX_TREEMAP_TILES {
            for row in non_zero {
                treemap_tiles.push(row_to_treemap_tile(row));
            }
        } else {
            for row in &non_zero[..MAX_TREEMAP_TILES] {
                treemap_tiles.push(row_to_treemap_tile(row));
            }
            let tail = &non_zero[MAX_TREEMAP_TILES..];
            let mut rest_alloc: u64 = 0;
            let mut rest_logic: u64 = 0;
            let mut rest_files: u64 = 0;
            let mut rest_folders: u64 = 0;
            let mut rest_skipped: u64 = 0;
            for r in tail {
                rest_alloc = rest_alloc.saturating_add(r.allocated_bytes.unwrap_or(0));
                rest_logic = rest_logic.saturating_add(r.logical_bytes.unwrap_or(0));
                rest_files = rest_files.saturating_add(r.files_count);
                rest_folders =
                    rest_folders.saturating_add(if r.kind == ExplorerItemKind::Directory {
                        r.folders_count.saturating_add(1)
                    } else {
                        0
                    });
                rest_skipped = rest_skipped.saturating_add(r.skipped_count);
            }
            if rest_alloc > 0 {
                treemap_tiles.push(TreemapTile {
                    key: format!("other-tail:{target_dir_id}"),
                    name: format!("Other {} smaller items", tail.len()),
                    kind: ExplorerItemKind::RemainingFilesAggregate,
                    is_map_only_aggregate: true,
                    dir_id: None,
                    category: active_cat,
                    allocated_bytes: rest_alloc,
                    logical_bytes: rest_logic,
                    files_count: rest_files,
                    folders_count: rest_folders,
                    skipped_count: rest_skipped,
                });
            }
        }

        // Sort measured rows according to requested sort_field + sort_direction
        sort_measured_rows(&mut measured_rows, req.sort_field, req.sort_direction);
        skipped_rows.sort_by_key(|a| a.name.to_lowercase());

        let total_measured_items = measured_rows.len();
        let total_skipped_items = skipped_rows.len();

        // Measured rows come first; skipped ("Not scanned") entries follow so size sorts never claim 0 B
        let mut combined = measured_rows;
        combined.extend(skipped_rows);

        let limit = req.limit.clamp(1, 500);
        let mut revealed_index: Option<usize> = None;
        let safe_offset = if let Some(target_key) = req.reveal_key.as_deref() {
            if let Some(idx) = combined.iter().position(|r| r.key == target_key) {
                revealed_index = Some(idx);
                let half = limit / 2;
                let max_start = combined.len().saturating_sub(limit);
                idx.saturating_sub(half).min(max_start)
            } else {
                req.offset.min(combined.len())
            }
        } else {
            req.offset.min(combined.len())
        };
        let end = safe_offset.saturating_add(limit).min(combined.len());
        let paged_items = combined[safe_offset..end].to_vec();

        Ok(ExplorerListingResponse {
            scan_id: self.scan_id.clone(),
            volume_id: self.volume_id.clone(),
            current_dir_id: target_dir_id,
            parent_dir_id: if target_dir_id == 0 {
                None
            } else {
                dir.parent_id
            },
            current_path,
            breadcrumbs,
            dir_total_allocated_bytes: dir.subtree_allocated_bytes,
            dir_total_logical_bytes: dir.subtree_logical_bytes,
            dir_total_files_count: dir.subtree_files_count,
            dir_total_folders_count: dir.subtree_folders_count,
            dir_total_skipped_count: dir.subtree_skipped_count,
            filtered_allocated_bytes,
            filtered_logical_bytes,
            filtered_files_count,
            category_breakdown,
            treemap_tiles,
            items: paged_items,
            total_measured_items,
            total_skipped_items,
            offset: safe_offset,
            limit,
            revealed_index,
        })
    }

    pub fn query_largest_files(
        &self,
        req: &LargestFilesRequest,
    ) -> AppResult<LargestFilesResponse> {
        let default_env = SafetyEnvironmentSnapshot::default();
        let mount_path = Path::new(&self.mount_point);
        let empty = Path::new("");
        let default_ctx = SafetyPolicyContext {
            expected_volume_id: &self.volume_id,
            mount_root: mount_path,
            app_local_data_dir: empty,
            active_quarantine_root: empty,
            default_quarantine_root: empty,
            env: &default_env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: self.tree_has_windows_root_dir(),
        };
        self.query_largest_files_with_policy(req, &default_ctx)
    }

    pub fn query_largest_files_with_policy(
        &self,
        req: &LargestFilesRequest,
        policy_ctx: &SafetyPolicyContext<'_>,
    ) -> AppResult<LargestFilesResponse> {
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct RankedTreeFile {
            allocated_bytes: u64,
            logical_bytes: u64,
            name: String,
            dir_id: u32,
            file_idx: usize,
            full_path: String,
            parent_path: String,
            safety_hint: ScannedSafetyHint,
        }

        impl Ord for RankedTreeFile {
            fn cmp(&self, other: &Self) -> Ordering {
                self.allocated_bytes
                    .cmp(&other.allocated_bytes)
                    .then_with(|| self.logical_bytes.cmp(&other.logical_bytes))
                    .then_with(|| other.name.cmp(&self.name))
                    .then_with(|| other.dir_id.cmp(&self.dir_id))
            }
        }

        impl PartialOrd for RankedTreeFile {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        let cap = req.limit.clamp(1, 200);
        let active_cat = req.category_filter;
        let mount_root_path = Path::new(&self.mount_point);
        let mut heap: BinaryHeap<Reverse<RankedTreeFile>> = BinaryHeap::with_capacity(cap + 1);
        let mut user_files_matched = 0u64;
        let mut protected_files_matched = 0u64;
        let mut temp_files_matched = 0u64;
        let mut unverified_files_matched = 0u64;

        for (dir_idx, dir) in self.dirs.iter().enumerate() {
            if dir.vanished || dir.unreadable_reason.is_some() || dir.direct_files.is_empty() {
                continue;
            }
            let dir_id = dir_idx as u32;
            let (_, parent_path) = self.build_breadcrumbs(dir_id);

            for (file_idx, file) in dir.direct_files.iter().enumerate() {
                if let Some(cat) = active_cat {
                    if file.category != cat {
                        continue;
                    }
                }
                let full_path =
                    crate::domain::platform::join_child_display_path(&parent_path, &file.name);
                let hint =
                    classify_scanned_tree_path(Path::new(&full_path), mount_root_path, policy_ctx);
                match hint.group {
                    ScannedFileGroup::PersonalCandidate => {
                        user_files_matched = user_files_matched.saturating_add(1);
                    }
                    ScannedFileGroup::Protected => {
                        protected_files_matched = protected_files_matched.saturating_add(1);
                    }
                    ScannedFileGroup::TemporaryCandidate => {
                        temp_files_matched = temp_files_matched.saturating_add(1);
                    }
                    ScannedFileGroup::CheckRequired => {
                        unverified_files_matched = unverified_files_matched.saturating_add(1);
                    }
                }

                let matches_scope = match req.scope {
                    LargestFilesScope::UserFiles => {
                        hint.group == ScannedFileGroup::PersonalCandidate
                    }
                    LargestFilesScope::AllFiles => true,
                    LargestFilesScope::SystemAndProtected => {
                        hint.group == ScannedFileGroup::Protected
                    }
                };
                if !matches_scope {
                    continue;
                }

                if heap.len() >= cap {
                    if let Some(smallest) = heap.peek() {
                        if file.allocated_bytes < smallest.0.allocated_bytes {
                            continue;
                        }
                    }
                }

                let candidate = RankedTreeFile {
                    allocated_bytes: file.allocated_bytes,
                    logical_bytes: file.logical_bytes,
                    name: file.name.clone(),
                    dir_id,
                    file_idx,
                    full_path,
                    parent_path: parent_path.clone(),
                    safety_hint: hint,
                };
                if heap.len() < cap {
                    heap.push(Reverse(candidate));
                } else if heap.peek().is_some_and(|sm| candidate > sm.0) {
                    let _ = heap.pop();
                    heap.push(Reverse(candidate));
                }
            }
        }

        let mut winners: Vec<RankedTreeFile> = heap.into_iter().map(|r| r.0).collect();
        winners.sort_by(|a, b| b.cmp(a));

        let mut items: Vec<LargestFileItem> = Vec::with_capacity(winners.len());
        for w in winners {
            let Some(dir_node) = self.dirs.get(w.dir_id as usize) else {
                continue;
            };
            let Some(file_rec) = dir_node.direct_files.get(w.file_idx) else {
                continue;
            };
            items.push(LargestFileItem {
                key: format!("file:{}:{}", w.dir_id, w.file_idx),
                name: file_rec.name.clone(),
                path: w.full_path,
                parent_path: w.parent_path,
                parent_dir_id: w.dir_id,
                category: file_rec.category,
                extension: extract_lowercase_extension(&file_rec.name),
                allocated_bytes: file_rec.allocated_bytes,
                logical_bytes: file_rec.logical_bytes,
                safety_hint: w.safety_hint,
            });
        }

        let total_files_scanned = if let Some(root) = self.dirs.first() {
            if let Some(cat) = active_cat {
                root.subtree_category_stats[cat.as_index()].files_count
            } else {
                root.subtree_files_count
            }
        } else {
            0
        };

        Ok(LargestFilesResponse {
            scan_id: self.scan_id.clone(),
            volume_id: self.volume_id.clone(),
            scope: req.scope,
            items,
            total_files_scanned,
            user_files_matched,
            protected_files_matched,
            temp_files_matched,
            unverified_files_matched,
        })
    }

    pub fn can_encode_binary(&self) -> bool {
        !self.dirs.is_empty() && self.dirs.len() <= MAX_DECODED_DIRS
    }

    pub fn encode_binary(&self) -> Option<Vec<u8>> {
        if !self.can_encode_binary() {
            return None;
        }
        let mut out = Vec::with_capacity(self.dirs.len().saturating_mul(96).saturating_add(64));
        out.extend_from_slice(BINARY_MAGIC);
        write_str(&mut out, &self.scan_id);
        write_str(&mut out, &self.volume_id);
        write_str(&mut out, &self.mount_point);
        write_u32(&mut out, self.dirs.len() as u32);

        for dir in &self.dirs {
            write_u32(&mut out, dir.dir_id);
            match dir.parent_id {
                Some(pid) => {
                    out.push(1);
                    write_u32(&mut out, pid);
                }
                None => out.push(0),
            }
            write_u32(&mut out, dir.depth);
            write_str(&mut out, &dir.name);
            match dir.unreadable_reason {
                Some(r) => {
                    out.push(1);
                    out.push(encode_skip_reason(r));
                }
                None => out.push(0),
            }
            out.push(u8::from(dir.vanished));

            write_u32(&mut out, dir.child_dir_ids.len() as u32);
            for &cid in &dir.child_dir_ids {
                write_u32(&mut out, cid);
            }

            write_u32(&mut out, dir.direct_files.len() as u32);
            for f in &dir.direct_files {
                write_str(&mut out, &f.name);
                write_u64(&mut out, f.allocated_bytes);
                write_u64(&mut out, f.logical_bytes);
                out.push(f.category as u8);
            }

            write_u32(&mut out, dir.skipped_children.len() as u32);
            for sk in &dir.skipped_children {
                write_str(&mut out, &sk.name);
                out.push(encode_skip_reason(sk.reason));
            }

            write_u64(&mut out, dir.direct_skipped_count);
            write_u64(&mut out, dir.omitted_files_count);
            write_u64(&mut out, dir.omitted_allocated_bytes);
            write_u64(&mut out, dir.omitted_logical_bytes);
            write_category_stats_array(&mut out, &dir.omitted_category_stats);

            write_u64(&mut out, dir.subtree_allocated_bytes);
            write_u64(&mut out, dir.subtree_logical_bytes);
            write_u64(&mut out, dir.subtree_files_count);
            write_u64(&mut out, dir.subtree_folders_count);
            write_u64(&mut out, dir.subtree_skipped_count);
            write_category_stats_array(&mut out, &dir.subtree_category_stats);
        }

        Some(out)
    }

    pub fn encode_compressed_binary(&self) -> Option<EncodedTreeBlob> {
        let raw = self.encode_binary()?;
        let uncompressed_bytes = raw.len();
        if uncompressed_bytes > MAX_DECOMPRESSED_TREE_BYTES {
            return None;
        }

        let mut compressed = Vec::with_capacity((uncompressed_bytes / 4).max(64));
        compressed.extend_from_slice(COMPRESSED_BINARY_MAGIC);
        let mut encoder = ZlibEncoder::new(compressed, Compression::fast());
        if encoder.write_all(&raw).is_err() {
            return None;
        }
        let finished = encoder.finish().ok()?;
        Some(EncodedTreeBlob {
            encoding: TreeBlobEncoding::ZlibV1,
            uncompressed_bytes,
            bytes: finished,
        })
    }

    pub fn decode_binary(bytes: &[u8]) -> AppResult<Self> {
        if bytes.starts_with(COMPRESSED_BINARY_MAGIC) {
            let payload = &bytes[COMPRESSED_BINARY_MAGIC.len()..];
            let mut decoder =
                ZlibDecoder::new(payload).take((MAX_DECOMPRESSED_TREE_BYTES as u64) + 1);
            let mut decompressed = Vec::new();
            decoder.read_to_end(&mut decompressed).map_err(|e| {
                AppError::Internal(format!(
                    "Failed decompressing persisted scan tree blob: {e}"
                ))
            })?;
            if decompressed.len() > MAX_DECOMPRESSED_TREE_BYTES {
                return Err(AppError::Internal(
                    "Compressed scan tree exceeds maximum decompressed safety bound.".into(),
                ));
            }
            return Self::decode_raw_binary(&decompressed);
        }

        Self::decode_raw_binary(bytes)
    }

    fn decode_raw_binary(bytes: &[u8]) -> AppResult<Self> {
        let mut cur = ByteCursor::new(bytes);
        let magic = cur.read_exact(8)?;
        if magic != BINARY_MAGIC {
            return Err(AppError::Internal(
                "Invalid or unsupported persisted scan tree header.".into(),
            ));
        }

        let scan_id = cur.read_str()?;
        let volume_id = cur.read_str()?;
        let mount_point = cur.read_str()?;
        let num_dirs = cur.read_u32()? as usize;
        if num_dirs == 0 || num_dirs > MAX_DECODED_DIRS {
            return Err(AppError::Internal(format!(
                "Persisted scan tree directory count ({num_dirs}) is out of bounds."
            )));
        }

        let mut dirs = Vec::with_capacity(num_dirs.min(65_536));
        for expected_idx in 0..num_dirs {
            let dir_id = cur.read_u32()?;
            if dir_id as usize != expected_idx {
                return Err(AppError::Internal(
                    "Persisted scan tree directory index mismatch.".into(),
                ));
            }
            let has_parent = cur.read_u8()?;
            let parent_id = match has_parent {
                0 => None,
                1 => {
                    let pid = cur.read_u32()?;
                    if pid as usize >= num_dirs || pid == dir_id {
                        return Err(AppError::Internal(
                            "Persisted scan tree parent index out of bounds.".into(),
                        ));
                    }
                    Some(pid)
                }
                _ => {
                    return Err(AppError::Internal(
                        "Invalid parent flag in persisted scan tree.".into(),
                    ))
                }
            };
            let depth = cur.read_u32()?;
            let name = cur.read_str()?;
            let has_unreadable = cur.read_u8()?;
            let unreadable_reason = match has_unreadable {
                0 => None,
                1 => Some(decode_skip_reason(cur.read_u8()?)?),
                _ => {
                    return Err(AppError::Internal(
                        "Invalid unreadable flag in persisted scan tree.".into(),
                    ))
                }
            };
            let vanished = match cur.read_u8()? {
                0 => false,
                1 => true,
                _ => {
                    return Err(AppError::Internal(
                        "Invalid vanished flag in persisted scan tree.".into(),
                    ))
                }
            };

            let child_len = cur.read_u32()? as usize;
            if child_len > num_dirs {
                return Err(AppError::Internal(
                    "Persisted scan tree child count exceeds total directories.".into(),
                ));
            }
            let mut child_dir_ids = Vec::with_capacity(child_len.min(4096));
            for _ in 0..child_len {
                let cid = cur.read_u32()?;
                if cid as usize >= num_dirs || cid == dir_id {
                    return Err(AppError::Internal(
                        "Persisted scan tree child directory index out of bounds.".into(),
                    ));
                }
                child_dir_ids.push(cid);
            }

            let files_len = cur.read_u32()? as usize;
            if files_len > MAX_DECODED_FILES_PER_DIR {
                return Err(AppError::Internal(
                    "Persisted scan tree direct file count exceeds safety limit.".into(),
                ));
            }
            let mut direct_files = Vec::with_capacity(files_len.min(512));
            for _ in 0..files_len {
                let fname = cur.read_str()?;
                let falloc = cur.read_u64()?;
                let flogic = cur.read_u64()?;
                let fcat = FileCategory::from_u8(cur.read_u8()?).ok_or_else(|| {
                    AppError::Internal("Unknown file category code in scan tree.".into())
                })?;
                direct_files.push(DirectFileRecord {
                    name: fname,
                    allocated_bytes: falloc,
                    logical_bytes: flogic,
                    category: fcat,
                });
            }

            let skipped_len = cur.read_u32()? as usize;
            if skipped_len > MAX_DECODED_SKIPPED_PER_DIR {
                return Err(AppError::Internal(
                    "Persisted scan tree skipped child count exceeds safety limit.".into(),
                ));
            }
            let mut skipped_children = Vec::with_capacity(skipped_len.min(64));
            for _ in 0..skipped_len {
                let sname = cur.read_str()?;
                let sreason = decode_skip_reason(cur.read_u8()?)?;
                skipped_children.push(SkippedChildRecord {
                    name: sname,
                    reason: sreason,
                });
            }

            let direct_skipped_count = cur.read_u64()?;
            let omitted_files_count = cur.read_u64()?;
            let omitted_allocated_bytes = cur.read_u64()?;
            let omitted_logical_bytes = cur.read_u64()?;
            let omitted_category_stats = cur.read_category_stats_array()?;

            let subtree_allocated_bytes = cur.read_u64()?;
            let subtree_logical_bytes = cur.read_u64()?;
            let subtree_files_count = cur.read_u64()?;
            let subtree_folders_count = cur.read_u64()?;
            let subtree_skipped_count = cur.read_u64()?;
            let subtree_category_stats = cur.read_category_stats_array()?;

            dirs.push(DirNode {
                dir_id,
                parent_id,
                depth,
                name,
                unreadable_reason,
                vanished,
                child_dir_ids,
                direct_files,
                skipped_children,
                direct_skipped_count,
                omitted_files_count,
                omitted_allocated_bytes,
                omitted_logical_bytes,
                omitted_category_stats,
                subtree_allocated_bytes,
                subtree_logical_bytes,
                subtree_files_count,
                subtree_folders_count,
                subtree_skipped_count,
                subtree_category_stats,
            });
        }

        if cur.pos != bytes.len() {
            return Err(AppError::Internal(
                "Trailing unexpected bytes in persisted scan tree.".into(),
            ));
        }

        Ok(Self {
            scan_id,
            volume_id,
            mount_point,
            dirs,
        })
    }
}

fn row_to_treemap_tile(row: &ExplorerItemRow) -> TreemapTile {
    TreemapTile {
        key: row.key.clone(),
        name: row.name.clone(),
        kind: row.kind,
        is_map_only_aggregate: false,
        dir_id: row.dir_id,
        category: row.category,
        allocated_bytes: row.allocated_bytes.unwrap_or(0),
        logical_bytes: row.logical_bytes.unwrap_or(0),
        files_count: row.files_count,
        folders_count: row.folders_count,
        skipped_count: row.skipped_count,
    }
}

fn sort_measured_rows(
    rows: &mut [ExplorerItemRow],
    field: ExplorerSortField,
    direction: SortDirection,
) {
    rows.sort_by(|a, b| {
        let cmp = match field {
            ExplorerSortField::EstimatedBytes => a
                .allocated_bytes
                .unwrap_or(0)
                .cmp(&b.allocated_bytes.unwrap_or(0))
                .then_with(|| {
                    a.logical_bytes
                        .unwrap_or(0)
                        .cmp(&b.logical_bytes.unwrap_or(0))
                }),
            ExplorerSortField::LogicalBytes => a
                .logical_bytes
                .unwrap_or(0)
                .cmp(&b.logical_bytes.unwrap_or(0))
                .then_with(|| {
                    a.allocated_bytes
                        .unwrap_or(0)
                        .cmp(&b.allocated_bytes.unwrap_or(0))
                }),
            ExplorerSortField::FilesCount => a.files_count.cmp(&b.files_count).then_with(|| {
                a.allocated_bytes
                    .unwrap_or(0)
                    .cmp(&b.allocated_bytes.unwrap_or(0))
            }),
            ExplorerSortField::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        };

        let directed = match direction {
            SortDirection::Asc => cmp,
            SortDirection::Desc => cmp.reverse(),
        };

        directed.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

const fn encode_skip_reason(reason: SkipReason) -> u8 {
    match reason {
        SkipReason::AccessDenied => 1,
        SkipReason::JunctionOrMountPoint => 2,
        SkipReason::Symlink => 3,
        SkipReason::OtherReparse => 4,
        SkipReason::IoError => 5,
    }
}

fn decode_skip_reason(code: u8) -> AppResult<SkipReason> {
    match code {
        1 => Ok(SkipReason::AccessDenied),
        2 => Ok(SkipReason::JunctionOrMountPoint),
        3 => Ok(SkipReason::Symlink),
        4 => Ok(SkipReason::OtherReparse),
        5 => Ok(SkipReason::IoError),
        _ => Err(AppError::Internal(format!(
            "Unknown skip reason byte ({code}) in persisted scan tree."
        ))),
    }
}

fn write_u32(out: &mut Vec<u8>, val: u32) {
    out.extend_from_slice(&val.to_le_bytes());
}

fn write_u64(out: &mut Vec<u8>, val: u64) {
    out.extend_from_slice(&val.to_le_bytes());
}

fn write_str(out: &mut Vec<u8>, val: &str) {
    let bytes = val.as_bytes();
    write_u32(out, bytes.len() as u32);
    out.extend_from_slice(bytes);
}

fn write_category_stats_array(out: &mut Vec<u8>, arr: &[CategoryStats; FILE_CATEGORY_COUNT]) {
    let non_zero_count = arr.iter().filter(|s| s.files_count > 0).count() as u8;
    out.push(non_zero_count);
    for (idx, stats) in arr.iter().enumerate() {
        if stats.files_count > 0 {
            out.push(idx as u8);
            write_u64(out, stats.allocated_bytes);
            write_u64(out, stats.logical_bytes);
            write_u64(out, stats.files_count);
        }
    }
}

struct ByteCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_exact(&mut self, len: usize) -> AppResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| AppError::Internal("Scan tree cursor overflow.".into()))?;
        if end > self.buf.len() {
            return Err(AppError::Internal(
                "Unexpected EOF while decoding persisted scan tree.".into(),
            ));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> AppResult<u8> {
        Ok(self.read_exact(1)?[0])
    }

    fn read_u32(&mut self) -> AppResult<u32> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> AppResult<u64> {
        let b = self.read_exact(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_str(&mut self) -> AppResult<String> {
        let len = self.read_u32()? as usize;
        if len > MAX_DECODED_STRING_BYTES {
            return Err(AppError::Internal(
                "Persisted scan tree string length exceeds safety bound.".into(),
            ));
        }
        let raw = self.read_exact(len)?;
        std::str::from_utf8(raw)
            .map(str::to_owned)
            .map_err(|_| AppError::Internal("Invalid UTF-8 in persisted scan tree.".into()))
    }

    fn read_category_stats_array(&mut self) -> AppResult<[CategoryStats; FILE_CATEGORY_COUNT]> {
        let mut arr = [CategoryStats::default(); FILE_CATEGORY_COUNT];
        let count = self.read_u8()? as usize;
        if count > FILE_CATEGORY_COUNT {
            return Err(AppError::Internal(
                "Persisted category stats count exceeds FILE_CATEGORY_COUNT.".into(),
            ));
        }
        for _ in 0..count {
            let idx = self.read_u8()? as usize;
            if idx >= FILE_CATEGORY_COUNT {
                return Err(AppError::Internal(
                    "Persisted category index out of bounds.".into(),
                ));
            }
            arr[idx] = CategoryStats {
                allocated_bytes: self.read_u64()?,
                logical_bytes: self.read_u64()?,
                files_count: self.read_u64()?,
            };
        }
        Ok(arr)
    }
}

/// Thread-safe bounded LRU cache holding up to `MAX_CACHED_TREES` decoded `Arc<ScanTreeIndex>`
/// entries keyed by `(volume_id, scan_id)` so Explorer navigation and Storage Detective
/// snapshot-pair inspections stay sub-millisecond without unbounded RAM growth.
#[derive(Default)]
pub struct ScanTreeCache {
    entries: Mutex<VecDeque<Arc<ScanTreeIndex>>>,
}

impl ScanTreeCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(VecDeque::with_capacity(MAX_CACHED_TREES + 1)),
        }
    }

    pub fn put(&self, tree: Arc<ScanTreeIndex>) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.retain(|existing| {
                !(existing.volume_id == tree.volume_id && existing.scan_id == tree.scan_id)
            });
            guard.push_front(tree);
            while guard.len() > MAX_CACHED_TREES {
                guard.pop_back();
            }
        }
    }

    pub fn put_if_absent_for_volume(&self, tree: Arc<ScanTreeIndex>) {
        if let Ok(mut guard) = self.entries.lock() {
            if let Some(pos) = guard.iter().position(|existing| {
                existing.volume_id == tree.volume_id && existing.scan_id == tree.scan_id
            }) {
                if let Some(hit) = guard.remove(pos) {
                    guard.push_front(hit);
                }
                return;
            }
            guard.push_front(tree);
            while guard.len() > MAX_CACHED_TREES {
                guard.pop_back();
            }
        }
    }

    pub fn evict(&self, volume_id: &str, scan_id: &str) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.retain(|existing| {
                !(existing.volume_id == volume_id && existing.scan_id == scan_id)
            });
        }
    }

    pub fn get_matching(&self, volume_id: &str, scan_id: &str) -> Option<Arc<ScanTreeIndex>> {
        let mut guard = self.entries.lock().ok()?;
        let pos = guard
            .iter()
            .position(|existing| existing.volume_id == volume_id && existing.scan_id == scan_id)?;
        let hit = guard.remove(pos)?;
        let cloned = Arc::clone(&hit);
        guard.push_front(hit);
        Some(cloned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_sample_tree() -> ScanTreeIndex {
        // 0: D:\
        //   1: Projects (dir)
        //      3: App (dir, 250 small .rs files -> tests >200 cap + exact remainder)
        //   2: Media (dir, 2 video files)
        //   4: System Volume Information (AccessDenied dir)
        let mut root = PartialDirRecord::new(0, None, 0, "D:\\".into());
        root.add_regular_file("README.md".into(), 4096, 1200);
        root.add_skipped_child(
            "Documents and Settings".into(),
            SkipReason::JunctionOrMountPoint,
        );

        let projects = PartialDirRecord::new(1, Some(0), 1, "Projects".into());

        let mut media = PartialDirRecord::new(2, Some(0), 1, "Media".into());
        media.add_regular_file("trailer.mp4".into(), 50_000_000, 49_990_000);
        media.add_regular_file("clip.mkv".into(), 20_000_000, 19_995_000);

        let mut app = PartialDirRecord::new(3, Some(1), 2, "App".into());
        for i in 0..250u64 {
            let size = (i + 1) * 4096;
            app.add_regular_file(format!("mod_{i:03}.rs"), size, size - 100);
        }

        let mut svi = PartialDirRecord::new(4, Some(0), 1, "System Volume Information".into());
        svi.unreadable_reason = Some(SkipReason::AccessDenied);

        ScanTreeIndex::from_partial_records(
            "scan-test-1".into(),
            "vol:{test-d}".into(),
            "D:\\".into(),
            5,
            vec![root, projects, media, app, svi],
        )
    }

    #[test]
    fn rolls_up_nested_folder_totals_omitted_files_and_skipped_entries_accurately() {
        let tree = build_sample_tree();

        // 250 files of 1*4096 .. 250*4096 => sum = 250 * 251 / 2 * 4096 = 128,512,000
        let expected_app_alloc: u64 = (250 * 251 / 2) * 4096;
        let expected_media_alloc: u64 = 70_000_000;
        let expected_root_alloc = expected_app_alloc + expected_media_alloc + 4096;

        let root_node = &tree.dirs[0];
        assert_eq!(root_node.subtree_allocated_bytes, expected_root_alloc);
        assert_eq!(root_node.subtree_files_count, 253);
        // Folders under root: Projects(1), Media(2), App(3), plus SVI(4) counted once
        assert_eq!(root_node.subtree_folders_count, 4);
        // Skipped: 1 root junction + 1 AccessDenied child dir (SVI)
        assert_eq!(root_node.subtree_skipped_count, 2);

        // App folder has 200 retained direct files + 50 omitted smaller files (1..=50 * 4096)
        let app_node = &tree.dirs[3];
        assert_eq!(app_node.direct_files.len(), MAX_DIRECT_FILES_PER_DIR);
        assert_eq!(app_node.omitted_files_count, 50);
        assert_eq!(app_node.omitted_allocated_bytes, (50 * 51 / 2) * 4096);
        let retained_sum: u64 = app_node
            .direct_files
            .iter()
            .map(|f| f.allocated_bytes)
            .sum();
        assert_eq!(
            retained_sum + app_node.omitted_allocated_bytes,
            app_node.subtree_allocated_bytes
        );

        // Query root listing: verify Projects > Media > README.md, plus 2 skipped entries with None size
        let root_listing = tree
            .query_listing(&ExplorerListingRequest {
                volume_id: "vol:{test-d}".into(),
                scan_id: "scan-test-1".into(),
                dir_id: Some(0),
                focus_root_entry_name: None,
                reveal_key: None,
                category_filter: None,
                sort_field: ExplorerSortField::EstimatedBytes,
                sort_direction: SortDirection::Desc,
                offset: 0,
                limit: 200,
            })
            .expect("root listing");

        assert_eq!(root_listing.total_measured_items, 3);
        assert_eq!(root_listing.total_skipped_items, 2);
        assert_eq!(root_listing.items[0].name, "Projects");
        assert_eq!(
            root_listing.items[0].allocated_bytes,
            Some(expected_app_alloc)
        );
        assert_eq!(root_listing.items[1].name, "Media");
        assert_eq!(root_listing.items[2].name, "README.md");
        assert_eq!(root_listing.items[3].kind, ExplorerItemKind::SkippedEntry);
        assert_eq!(root_listing.items[3].allocated_bytes, None);

        // Filter root by Videos -> only Media folder appears with exact 70_000_000 bytes!
        let videos_listing = tree
            .query_listing(&ExplorerListingRequest {
                volume_id: "vol:{test-d}".into(),
                scan_id: "scan-test-1".into(),
                dir_id: Some(0),
                focus_root_entry_name: None,
                reveal_key: None,
                category_filter: Some(FileCategory::Videos),
                sort_field: ExplorerSortField::EstimatedBytes,
                sort_direction: SortDirection::Desc,
                offset: 0,
                limit: 200,
            })
            .expect("videos listing");

        assert_eq!(videos_listing.filtered_allocated_bytes, 70_000_000);
        assert_eq!(videos_listing.filtered_files_count, 2);
        assert_eq!(videos_listing.total_measured_items, 1);
        assert_eq!(videos_listing.total_skipped_items, 0);
        assert_eq!(videos_listing.items[0].name, "Media");

        // Drill into App (dir_id = 3) -> breadcrumbs D:\ > Projects > App + 201 measured items (200 + 1 remainder)
        let app_listing = tree
            .query_listing(&ExplorerListingRequest {
                volume_id: "vol:{test-d}".into(),
                scan_id: "scan-test-1".into(),
                dir_id: Some(3),
                focus_root_entry_name: None,
                reveal_key: None,
                category_filter: Some(FileCategory::CodeAndData),
                sort_field: ExplorerSortField::EstimatedBytes,
                sort_direction: SortDirection::Desc,
                offset: 0,
                limit: 250,
            })
            .expect("app listing");

        assert_eq!(app_listing.breadcrumbs.len(), 3);
        assert_eq!(app_listing.current_path, r"D:\Projects\App");
        assert_eq!(app_listing.total_measured_items, 201);
        let sum_items: u64 = app_listing
            .items
            .iter()
            .filter_map(|i| i.allocated_bytes)
            .sum();
        assert_eq!(sum_items, expected_app_alloc);
    }

    #[test]
    fn round_trips_binary_codec_and_rejects_corrupted_payloads_safely() {
        let original = build_sample_tree();
        let encoded = original.encode_binary().expect("encode valid tree");
        let decoded = ScanTreeIndex::decode_binary(&encoded).expect("decode valid tree");
        assert_eq!(decoded, original);

        // Truncated payload must fail cleanly without panic
        assert!(ScanTreeIndex::decode_binary(&encoded[..16]).is_err());
        // Bad magic must fail cleanly
        assert!(ScanTreeIndex::decode_binary(b"BADMAGIC12345678").is_err());
    }

    #[test]
    fn reveals_off_page_large_file_under_name_sort_with_bounded_window_and_marks_map_aggregate() {
        // Root (0) has 245 child directories ("dir_001" .. "dir_245", 1 MiB each)
        // plus 15 direct files including "zz_giant_capture.mp4" (50 GiB) => 260 visible rows!
        let mut records: Vec<PartialDirRecord> = Vec::with_capacity(246);
        let mut root = PartialDirRecord::new(0, None, 0, "D:\\".into());
        for f_idx in 1..=14u64 {
            root.add_regular_file(
                format!("clip_{f_idx:02}.mp4"),
                10 * 1024 * 1024,
                10 * 1024 * 1024,
            );
        }
        let giant_bytes: u64 = 50 * 1024 * 1024 * 1024;
        root.add_regular_file("zz_giant_capture.mp4".into(), giant_bytes, giant_bytes);
        records.push(root);

        for d_idx in 1..=245u32 {
            let mut sub = PartialDirRecord::new(d_idx, Some(0), 1, format!("dir_{d_idx:03}"));
            sub.add_regular_file("data.bin".into(), 1024 * 1024, 1024 * 1024);
            records.push(sub);
        }

        let tree = ScanTreeIndex::from_partial_records(
            "scan-260".into(),
            "vol:{test-260}".into(),
            "D:\\".into(),
            246,
            records,
        );

        // Page 1 under Name Ascending sort (limit = 200): "zz_giant_capture.mp4" is at index 259 (outside page 1)
        let first_page = tree
            .query_listing(&ExplorerListingRequest {
                volume_id: "vol:{test-260}".into(),
                scan_id: "scan-260".into(),
                dir_id: Some(0),
                focus_root_entry_name: None,
                reveal_key: None,
                category_filter: None,
                sort_field: ExplorerSortField::Name,
                sort_direction: SortDirection::Asc,
                offset: 0,
                limit: 200,
            })
            .expect("first page under Name asc");

        assert_eq!(first_page.total_measured_items, 260);
        assert_eq!(first_page.items.len(), 200);
        assert!(first_page
            .items
            .iter()
            .all(|r| r.name != "zz_giant_capture.mp4"));

        // Yet "zz_giant_capture.mp4" IS tile #0 on the treemap, and the last tile is a map-only aggregate!
        let giant_tile = &first_page.treemap_tiles[0];
        assert_eq!(giant_tile.name, "zz_giant_capture.mp4");
        assert!(!giant_tile.is_map_only_aggregate);

        let aggregate_tile = first_page.treemap_tiles.last().expect("tail tile");
        assert!(aggregate_tile.is_map_only_aggregate);
        assert!(aggregate_tile.name.starts_with("Other "));

        // Reveal "zz_giant_capture.mp4" while preserving Name Asc sort & bounded 200-row limit
        let revealed = tree
            .query_listing(&ExplorerListingRequest {
                volume_id: "vol:{test-260}".into(),
                scan_id: "scan-260".into(),
                dir_id: Some(0),
                focus_root_entry_name: None,
                reveal_key: Some(giant_tile.key.clone()),
                category_filter: None,
                sort_field: ExplorerSortField::Name,
                sort_direction: SortDirection::Asc,
                offset: 0,
                limit: 200,
            })
            .expect("revealed window");

        assert_eq!(revealed.revealed_index, Some(259));
        assert_eq!(revealed.offset, 60);
        assert_eq!(revealed.items.len(), 200);
        assert_eq!(
            revealed.items.last().map(|r| r.name.as_str()),
            Some("zz_giant_capture.mp4")
        );
        // Confirm Name ascending order is preserved across the bounded window
        assert!(revealed
            .items
            .windows(2)
            .all(|pair| pair[0].name.to_lowercase() <= pair[1].name.to_lowercase()));
    }

    #[test]
    fn compresses_zlib_v1_tree_and_enforces_bounded_lru_cache() {
        let tree = build_sample_tree();
        let compressed = tree
            .encode_compressed_binary()
            .expect("encode compressed tree");
        assert_eq!(compressed.encoding, TreeBlobEncoding::ZlibV1);
        assert!(compressed.bytes.len() < compressed.uncompressed_bytes);

        let decoded =
            ScanTreeIndex::decode_binary(&compressed.bytes).expect("decode compressed tree");
        assert_eq!(tree, decoded);

        // Verify 3-slot LRU cache eviction keyed by (volume_id, scan_id)
        let cache = ScanTreeCache::new();
        for idx in 1..=4 {
            let mut copy = tree.clone();
            copy.scan_id = format!("scan-lru-{idx}");
            cache.put(Arc::new(copy));
        }

        // scan-lru-1 was evicted when scan-lru-4 arrived; 2, 3, 4 remain
        assert!(cache.get_matching("vol:{test-d}", "scan-lru-1").is_none());
        // Touch scan-lru-2 so it moves to MRU front
        assert!(cache.get_matching("vol:{test-d}", "scan-lru-2").is_some());

        let mut copy5 = tree;
        copy5.scan_id = "scan-lru-5".into();
        cache.put(Arc::new(copy5));

        // scan-lru-3 was oldest untouched -> evicted; scan-lru-2 stays cached!
        assert!(cache.get_matching("vol:{test-d}", "scan-lru-3").is_none());
        assert!(cache.get_matching("vol:{test-d}", "scan-lru-2").is_some());
        assert!(cache.get_matching("vol:{test-d}", "scan-lru-4").is_some());
        assert!(cache.get_matching("vol:{test-d}", "scan-lru-5").is_some());
    }

    #[test]
    fn queries_largest_files_across_nested_directories_with_category_filter() {
        let tree = build_sample_tree();
        let win_env = SafetyEnvironmentSnapshot {
            os_family: crate::domain::platform::HostOsFamily::Windows,
            ..SafetyEnvironmentSnapshot::default()
        };
        let unverified_ctx = SafetyPolicyContext {
            expected_volume_id: "vol:{test-d}",
            mount_root: Path::new("D:\\"),
            app_local_data_dir: Path::new(""),
            active_quarantine_root: Path::new(""),
            default_quarantine_root: Path::new(""),
            env: &win_env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: false,
        };

        let top = tree
            .query_largest_files_with_policy(
                &LargestFilesRequest {
                    volume_id: "vol:{test-d}".into(),
                    scan_id: "scan-test-1".into(),
                    scope: LargestFilesScope::AllFiles,
                    category_filter: None,
                    limit: 3,
                },
                &unverified_ctx,
            )
            .expect("largest files query");

        assert_eq!(top.items.len(), 3);
        assert!(top
            .items
            .windows(2)
            .all(|pair| pair[0].allocated_bytes >= pair[1].allocated_bytes));
        assert!(top.items[0].path.starts_with(r"D:\"));
        assert!(top.items[0].key.starts_with("file:"));

        // Without a verified personal root on D:\, `UserFiles` stays empty (`unverified_files_matched > 0`)
        let unverified_user_query = tree
            .query_largest_files_with_policy(
                &LargestFilesRequest {
                    volume_id: "vol:{test-d}".into(),
                    scan_id: "scan-test-1".into(),
                    scope: LargestFilesScope::UserFiles,
                    category_filter: Some(FileCategory::Videos),
                    limit: 10,
                },
                &unverified_ctx,
            )
            .expect("unverified largest videos");
        assert!(unverified_user_query.items.is_empty());
        assert_eq!(unverified_user_query.unverified_files_matched, 2);

        // Once `D:\Media` is registered as a verified personal root, `UserFiles` surfaces those videos
        let verified_roots = vec![std::path::PathBuf::from(r"D:\Media")];
        let verified_ctx = SafetyPolicyContext {
            expected_volume_id: "vol:{test-d}",
            mount_root: Path::new("D:\\"),
            app_local_data_dir: Path::new(""),
            active_quarantine_root: Path::new(""),
            default_quarantine_root: Path::new(""),
            env: &win_env,
            verified_personal_roots: &verified_roots,
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: false,
        };
        let only_videos = tree
            .query_largest_files_with_policy(
                &LargestFilesRequest {
                    volume_id: "vol:{test-d}".into(),
                    scan_id: "scan-test-1".into(),
                    scope: LargestFilesScope::UserFiles,
                    category_filter: Some(FileCategory::Videos),
                    limit: 10,
                },
                &verified_ctx,
            )
            .expect("filtered largest videos");
        assert_eq!(only_videos.items.len(), 2);
        assert!(only_videos
            .items
            .iter()
            .all(|item| item.category == FileCategory::Videos));
    }

    #[test]
    fn v121_followup_largest_files_separates_protected_temporary_personal_and_unverified_groups() {
        // 0: C:\  (pagefile.sys)
        //   1: Windows
        //     2: System32 (ntoskrnl.exe)
        //   3: Users
        //     4: Alice
        //       5: Videos (capture_4k.mp4)
        //       6: AppData
        //         7: Local
        //           8: Temp (MSI8F42.tmp, ~DF4B10.tmp)
        //   9: UnverifiedScratch (raw_capture.bin)
        let mut root = PartialDirRecord::new(0, None, 0, "C:\\".into());
        root.add_regular_file("pagefile.sys".into(), 16 * 1024 * 1024, 16 * 1024 * 1024);

        let win = PartialDirRecord::new(1, Some(0), 1, "Windows".into());
        let mut sys32 = PartialDirRecord::new(2, Some(1), 2, "System32".into());
        sys32.add_regular_file("ntoskrnl.exe".into(), 12 * 1024 * 1024, 12 * 1024 * 1024);

        let users = PartialDirRecord::new(3, Some(0), 1, "Users".into());
        let alice = PartialDirRecord::new(4, Some(3), 2, "Alice".into());
        let mut videos = PartialDirRecord::new(5, Some(4), 3, "Videos".into());
        videos.add_regular_file("capture_4k.mp4".into(), 8 * 1024 * 1024, 8 * 1024 * 1024);

        let appdata = PartialDirRecord::new(6, Some(4), 3, "AppData".into());
        let local = PartialDirRecord::new(7, Some(6), 4, "Local".into());
        let mut temp_dir = PartialDirRecord::new(8, Some(7), 5, "Temp".into());
        temp_dir.add_regular_file("MSI8F42.tmp".into(), 4 * 1024 * 1024, 4 * 1024 * 1024);
        temp_dir.add_regular_file("~DF4B10.tmp".into(), 2 * 1024 * 1024, 2 * 1024 * 1024);

        let mut scratch = PartialDirRecord::new(9, Some(0), 1, "UnverifiedScratch".into());
        scratch.add_regular_file("raw_capture.bin".into(), 6 * 1024 * 1024, 6 * 1024 * 1024);

        let tree = ScanTreeIndex::from_partial_records(
            "scan-v121-groups".into(),
            "vol:{test-c}".into(),
            "C:\\".into(),
            10,
            vec![
                root, win, sys32, users, alice, videos, appdata, local, temp_dir, scratch,
            ],
        );

        let env = SafetyEnvironmentSnapshot {
            os_family: crate::domain::platform::HostOsFamily::Windows,
            current_uid: None,
            windows_dir: Some(std::path::PathBuf::from(r"C:\Windows")),
            system_dir: Some(std::path::PathBuf::from(r"C:\Windows\System32")),
            system_x86_dir: None,
            program_files_dirs: vec![std::path::PathBuf::from(r"C:\Program Files")],
            program_data_dir: Some(std::path::PathBuf::from(r"C:\ProgramData")),
            users_root_dir: Some(std::path::PathBuf::from(r"C:\Users")),
            public_profile_dir: Some(std::path::PathBuf::from(r"C:\Users\Public")),
            current_user_profile_dir: Some(std::path::PathBuf::from(r"C:\Users\Alice")),
            current_user_local_appdata_dir: Some(std::path::PathBuf::from(
                r"C:\Users\Alice\AppData\Local",
            )),
            current_user_roaming_appdata_dir: None,
            current_user_locallow_appdata_dir: None,
            current_user_approved_known_dirs: vec![std::path::PathBuf::from(
                r"C:\Users\Alice\Videos",
            )],
            extra_protected_dirs: Vec::new(),
            system_temp_dir: Some(std::path::PathBuf::from(
                r"C:\Users\Alice\AppData\Local\Temp",
            )),
            current_exe_path: None,
            gravity_install_dirs: Vec::new(),
        };
        let app_data =
            std::path::PathBuf::from(r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective");
        let vault = app_data.join("quarantine");
        let ctx = SafetyPolicyContext {
            expected_volume_id: "vol:{test-c}",
            mount_root: Path::new(r"C:\"),
            app_local_data_dir: &app_data,
            active_quarantine_root: &vault,
            default_quarantine_root: &vault,
            env: &env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: true,
        };

        // 1. System & protected MUST contain ONLY `Protected` files — zero temporary candidates!
        let sys_res = tree
            .query_largest_files_with_policy(
                &LargestFilesRequest {
                    volume_id: "vol:{test-c}".into(),
                    scan_id: "scan-v121-groups".into(),
                    scope: LargestFilesScope::SystemAndProtected,
                    category_filter: None,
                    limit: 50,
                },
                &ctx,
            )
            .expect("SystemAndProtected query");
        let sys_names: Vec<&str> = sys_res.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(sys_names, vec!["pagefile.sys", "ntoskrnl.exe"]);
        assert!(sys_res
            .items
            .iter()
            .all(|i| i.safety_hint.group == ScannedFileGroup::Protected));

        // 2. Large user files MUST contain ONLY `PersonalCandidate` files (and badge says "Check required" until live approval!)
        let user_res = tree
            .query_largest_files_with_policy(
                &LargestFilesRequest {
                    volume_id: "vol:{test-c}".into(),
                    scan_id: "scan-v121-groups".into(),
                    scope: LargestFilesScope::UserFiles,
                    category_filter: None,
                    limit: 50,
                },
                &ctx,
            )
            .expect("UserFiles query");
        let user_names: Vec<&str> = user_res.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(user_names, vec!["capture_4k.mp4"]);
        assert_eq!(user_res.items[0].safety_hint.badge_label, "Check required");

        // 3. All files preserves 100% full disk accounting across all 4 groups
        let all_res = tree
            .query_largest_files_with_policy(
                &LargestFilesRequest {
                    volume_id: "vol:{test-c}".into(),
                    scan_id: "scan-v121-groups".into(),
                    scope: LargestFilesScope::AllFiles,
                    category_filter: None,
                    limit: 50,
                },
                &ctx,
            )
            .expect("AllFiles query");
        assert_eq!(all_res.items.len(), 6);
        assert_eq!(all_res.protected_files_matched, 2);
        assert_eq!(all_res.temp_files_matched, 2);
        assert_eq!(all_res.user_files_matched, 1);
        assert_eq!(all_res.unverified_files_matched, 1);
    }
}
