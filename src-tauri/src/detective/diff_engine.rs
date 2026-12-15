use std::collections::{HashMap, HashSet};

use crate::domain::detective::{
    CategoryDeltaItem, CoverageUncertaintySummary, DetectiveDiffRow, DetectiveDiffRowKind,
    DetectiveDiffSortField, DetectiveFolderInspectorRequest, DetectiveFolderInspectorResponse,
    DiffBreadcrumbSegment, DiffChangeKind, DiffConfidence, FolderHotspotItem,
    MeasurementGapRelation, SnapshotComparisonOverview, SnapshotSummary, MAX_HOTSPOT_FOLDERS,
};
use crate::domain::error::{AppError, AppResult};
use crate::domain::file_category::ALL_FILE_CATEGORIES;
use crate::scanner::tree_index::{DirNode, DirectFileRecord, ScanTreeIndex};

const RENAME_POLICY_NOTE: &str = "Snapshots store handle-free path and byte-size trees without NTFS File IDs or content hashes; GRAVITY never guesses file renames from matching byte sizes.";

pub const fn signed_delta(from: u64, to: u64) -> i64 {
    let diff = (to as i128) - (from as i128);
    if diff > (i64::MAX as i128) {
        i64::MAX
    } else if diff < (i64::MIN as i128) {
        i64::MIN
    } else {
        diff as i64
    }
}

fn rel_sep_for_mount(mount_point: &str) -> char {
    if crate::domain::platform::is_posix_rooted_str(mount_point) {
        '/'
    } else {
        '\\'
    }
}

fn join_rel_path_for_sep(parent_rel: &str, name: &str, sep: char) -> String {
    if parent_rel.is_empty() {
        name.to_string()
    } else {
        format!("{parent_rel}{sep}{name}")
    }
}

fn format_display_path(mount_point: &str, rel_path: &str) -> String {
    crate::domain::platform::join_mount_and_relative_display(mount_point, rel_path)
}

fn direct_own_allocated(dir: &DirNode, tree: &ScanTreeIndex) -> u64 {
    let mut children_sum: u64 = 0;
    for &cid in &dir.child_dir_ids {
        if let Some(child) = tree.dirs.get(cid as usize) {
            children_sum = children_sum.saturating_add(child.subtree_allocated_bytes);
        }
    }
    dir.subtree_allocated_bytes.saturating_sub(children_sum)
}

const UNREADABLE_ENTRIES_SENTINEL: &str = "<unreadable directory entries>";

fn could_be_skipped_in(dir: &DirNode, candidate_name: &str) -> bool {
    if !dir.is_traversable() {
        return true;
    }
    if (dir.direct_skipped_count as usize) > dir.skipped_children.len() {
        return true;
    }
    let folded = candidate_name.to_lowercase();
    dir.skipped_children.iter().any(|sk| {
        sk.name == UNREADABLE_ENTRIES_SENTINEL
            || sk.name == candidate_name
            || sk.name.to_lowercase() == folded
    })
}

fn count_grouped_dirs_recursive(dir: &DirNode, tree: &ScanTreeIndex) -> usize {
    let mut total = usize::from(dir.omitted_files_count > 0);
    for &cid in &dir.child_dir_ids {
        if let Some(child) = tree.dirs.get(cid as usize) {
            if !child.vanished {
                total += count_grouped_dirs_recursive(child, tree);
            }
        }
    }
    total
}

struct NamePairMatch {
    matched: Vec<(usize, usize)>,
    only_left: Vec<usize>,
    only_right: Vec<usize>,
}

fn allow_case_fold_for_mount(mount_point: &str) -> bool {
    // Only fold ASCII case on Windows paths; POSIX mounts (Linux AND case-sensitive APFS on macOS)
    // match exact-case siblings strictly so `Report.tar` and `report.tar` never collide.
    !crate::domain::platform::is_posix_rooted_str(mount_point)
}

/// Pairs sibling names across two snapshots:
/// 1. Exact case matches first (so case-sensitive siblings like `Foo` and `foo` stay distinct).
/// 2. Case-folded match (`to_lowercase()`) only when `allow_case_fold` is true (Windows / default APFS)
///    and unambiguous among remaining items.
fn pair_names<L, R, FL, FR>(
    left: &[L],
    right: &[R],
    allow_case_fold: bool,
    left_name: FL,
    right_name: FR,
) -> NamePairMatch
where
    FL: Fn(&L) -> &str,
    FR: Fn(&R) -> &str,
{
    let mut matched = Vec::new();
    let mut used_left = vec![false; left.len()];
    let mut used_right = vec![false; right.len()];

    // Pass 1: exact name match
    let mut right_exact: HashMap<&str, Vec<usize>> = HashMap::new();
    for (ri, item) in right.iter().enumerate() {
        right_exact.entry(right_name(item)).or_default().push(ri);
    }
    for (li, item) in left.iter().enumerate() {
        let ln = left_name(item);
        if let Some(candidates) = right_exact.get_mut(ln) {
            if let Some(ri) = candidates.iter().copied().find(|&idx| !used_right[idx]) {
                used_left[li] = true;
                used_right[ri] = true;
                matched.push((li, ri));
            }
        }
    }

    if allow_case_fold {
        // Pass 2: case-folded match when unique among remaining unmatched items
        let mut left_folded_counts: HashMap<String, usize> = HashMap::new();
        for (li, item) in left.iter().enumerate() {
            if !used_left[li] {
                *left_folded_counts
                    .entry(left_name(item).to_lowercase())
                    .or_insert(0) += 1;
            }
        }
        let mut right_folded_map: HashMap<String, Vec<usize>> = HashMap::new();
        for (ri, item) in right.iter().enumerate() {
            if !used_right[ri] {
                right_folded_map
                    .entry(right_name(item).to_lowercase())
                    .or_default()
                    .push(ri);
            }
        }

        for (li, item) in left.iter().enumerate() {
            if used_left[li] {
                continue;
            }
            let key = left_name(item).to_lowercase();
            if left_folded_counts.get(&key).copied().unwrap_or(0) != 1 {
                continue;
            }
            if let Some(r_list) = right_folded_map.get(&key) {
                if r_list.len() == 1 && !used_right[r_list[0]] {
                    let ri = r_list[0];
                    used_left[li] = true;
                    used_right[ri] = true;
                    matched.push((li, ri));
                }
            }
        }
    }

    let only_left = (0..left.len()).filter(|&i| !used_left[i]).collect();
    let only_right = (0..right.len()).filter(|&i| !used_right[i]).collect();

    NamePairMatch {
        matched,
        only_left,
        only_right,
    }
}

#[derive(Debug, Clone)]
struct AlignedSubtreeStats {
    has_coverage_flip: bool,
    coverage_flipped_count: usize,
    partial_coverage_count: usize,
    grouped_remainder_count: usize,
}

struct DiffCollector<'a> {
    from_tree: &'a ScanTreeIndex,
    to_tree: &'a ScanTreeIndex,
    display_mount: &'a str,
    growth_hotspots: Vec<FolderHotspotItem>,
    shrinkage_hotspots: Vec<FolderHotspotItem>,
    coverage_hotspots: Vec<FolderHotspotItem>,
    newly_unreadable_folders_count: usize,
    newly_unreadable_baseline_bytes: u64,
    newly_readable_folders_count: usize,
    newly_readable_target_bytes: u64,
}

impl<'a> DiffCollector<'a> {
    fn walk_matched_dirs(
        &mut self,
        a_dir_id: u32,
        b_dir_id: u32,
        rel_path: &str,
        collapsed_from: Option<&str>,
    ) -> AlignedSubtreeStats {
        let Some(a_dir) = self.from_tree.dirs.get(a_dir_id as usize) else {
            return AlignedSubtreeStats {
                has_coverage_flip: false,
                coverage_flipped_count: 0,
                partial_coverage_count: 0,
                grouped_remainder_count: 0,
            };
        };
        let Some(b_dir) = self.to_tree.dirs.get(b_dir_id as usize) else {
            return AlignedSubtreeStats {
                has_coverage_flip: false,
                coverage_flipped_count: 0,
                partial_coverage_count: 0,
                grouped_remainder_count: 0,
            };
        };

        let a_ok = a_dir.is_traversable();
        let b_ok = b_dir.is_traversable();

        // Readability flipped between the two snapshots
        if a_ok != b_ok {
            if !rel_path.is_empty() {
                if a_ok && !b_ok {
                    self.newly_unreadable_folders_count += 1;
                    self.newly_unreadable_baseline_bytes = self
                        .newly_unreadable_baseline_bytes
                        .saturating_add(a_dir.subtree_allocated_bytes);
                } else if !a_ok && b_ok {
                    self.newly_readable_folders_count += 1;
                    self.newly_readable_target_bytes = self
                        .newly_readable_target_bytes
                        .saturating_add(b_dir.subtree_allocated_bytes);
                }
                let note = if !a_ok {
                    "Directory was unreadable or skipped in the baseline snapshot and readable in the newer snapshot."
                } else {
                    "Directory was readable in the baseline snapshot and unreadable or skipped in the newer snapshot."
                };
                self.coverage_hotspots.push(FolderHotspotItem {
                    relative_path: rel_path.to_string(),
                    display_path: format_display_path(self.display_mount, rel_path),
                    name: b_dir.name.clone(),
                    collapsed_from_path: collapsed_from.map(str::to_string),
                    change_kind: DiffChangeKind::CoverageChanged,
                    confidence: DiffConfidence::UncertainCoverageChanged,
                    confidence_note: Some(note.to_string()),
                    from_allocated_bytes: a_ok.then_some(a_dir.subtree_allocated_bytes),
                    to_allocated_bytes: b_ok.then_some(b_dir.subtree_allocated_bytes),
                    allocated_delta_bytes: signed_delta(
                        if a_ok {
                            a_dir.subtree_allocated_bytes
                        } else {
                            0
                        },
                        if b_ok {
                            b_dir.subtree_allocated_bytes
                        } else {
                            0
                        },
                    ),
                    logical_delta_bytes: signed_delta(
                        if a_ok { a_dir.subtree_logical_bytes } else { 0 },
                        if b_ok { b_dir.subtree_logical_bytes } else { 0 },
                    ),
                    files_count_delta: signed_delta(
                        if a_ok { a_dir.subtree_files_count } else { 0 },
                        if b_ok { b_dir.subtree_files_count } else { 0 },
                    ),
                    from_skipped_count: a_dir.subtree_skipped_count,
                    to_skipped_count: b_dir.subtree_skipped_count,
                });
            }
            return AlignedSubtreeStats {
                has_coverage_flip: true,
                coverage_flipped_count: usize::from(!rel_path.is_empty()),
                partial_coverage_count: 0,
                grouped_remainder_count: usize::from(
                    a_dir.omitted_files_count > 0 || b_dir.omitted_files_count > 0,
                ),
            };
        }

        if !a_ok && !b_ok {
            return AlignedSubtreeStats {
                has_coverage_flip: false,
                coverage_flipped_count: 0,
                partial_coverage_count: usize::from(!rel_path.is_empty()),
                grouped_remainder_count: 0,
            };
        }

        // Both a_dir and b_dir are traversable. Pair child directories.
        let a_children: Vec<&DirNode> = a_dir
            .child_dir_ids
            .iter()
            .filter_map(|&cid| self.from_tree.dirs.get(cid as usize))
            .filter(|d| !d.vanished)
            .collect();
        let b_children: Vec<&DirNode> = b_dir
            .child_dir_ids
            .iter()
            .filter_map(|&cid| self.to_tree.dirs.get(cid as usize))
            .filter(|d| !d.vanished)
            .collect();

        let sep = rel_sep_for_mount(self.display_mount);
        let allow_fold = allow_case_fold_for_mount(self.display_mount);
        let pairing = pair_names(
            &a_children,
            &b_children,
            allow_fold,
            |d| &d.name,
            |d| &d.name,
        );

        let a_own_alloc = direct_own_allocated(a_dir, self.from_tree);
        let b_own_alloc = direct_own_allocated(b_dir, self.to_tree);
        let own_alloc_delta = signed_delta(a_own_alloc, b_own_alloc);

        // Count how many child branches have a non-zero delta or coverage change
        let mut active_child_branches = 0usize;
        for &(li, ri) in &pairing.matched {
            let ca = a_children[li];
            let cb = b_children[ri];
            if ca.is_traversable() != cb.is_traversable()
                || ca.subtree_allocated_bytes != cb.subtree_allocated_bytes
            {
                active_child_branches += 1;
            }
        }
        for &li in &pairing.only_left {
            let ca = a_children[li];
            if !ca.is_traversable()
                || ca.subtree_allocated_bytes > 0
                || could_be_skipped_in(b_dir, &ca.name)
            {
                active_child_branches += 1;
            }
        }
        for &ri in &pairing.only_right {
            let cb = b_children[ri];
            if !cb.is_traversable()
                || cb.subtree_allocated_bytes > 0
                || could_be_skipped_in(a_dir, &cb.name)
            {
                active_child_branches += 1;
            }
        }

        let is_single_child_passthrough =
            !rel_path.is_empty() && own_alloc_delta == 0 && active_child_branches == 1;
        let next_collapsed_origin = if is_single_child_passthrough {
            Some(collapsed_from.unwrap_or(rel_path))
        } else {
            None
        };

        let mut agg = AlignedSubtreeStats {
            has_coverage_flip: false,
            coverage_flipped_count: 0,
            partial_coverage_count: 0,
            grouped_remainder_count: usize::from(
                a_dir.omitted_files_count > 0 || b_dir.omitted_files_count > 0,
            ),
        };

        for &(li, ri) in &pairing.matched {
            let ca = a_children[li];
            let cb = b_children[ri];
            let child_rel = join_rel_path_for_sep(rel_path, &cb.name, sep);
            let pass_origin = if ca.subtree_allocated_bytes != cb.subtree_allocated_bytes
                || ca.is_traversable() != cb.is_traversable()
            {
                next_collapsed_origin
            } else {
                None
            };
            let sub = self.walk_matched_dirs(ca.dir_id, cb.dir_id, &child_rel, pass_origin);
            agg.has_coverage_flip |= sub.has_coverage_flip;
            agg.coverage_flipped_count += sub.coverage_flipped_count;
            agg.partial_coverage_count += sub.partial_coverage_count;
            agg.grouped_remainder_count += sub.grouped_remainder_count;
        }

        for &li in &pairing.only_left {
            let ca = a_children[li];
            let child_rel = join_rel_path_for_sep(rel_path, &ca.name, sep);
            let ambiguous_skip = could_be_skipped_in(b_dir, &ca.name) || !ca.is_traversable();
            let sub = self.walk_unmatched_dir(
                ca,
                self.from_tree,
                &child_rel,
                false,
                ambiguous_skip,
                next_collapsed_origin,
            );
            agg.has_coverage_flip |= sub.has_coverage_flip;
            agg.coverage_flipped_count += sub.coverage_flipped_count;
            agg.partial_coverage_count += sub.partial_coverage_count;
            agg.grouped_remainder_count += sub.grouped_remainder_count;
        }

        for &ri in &pairing.only_right {
            let cb = b_children[ri];
            let child_rel = join_rel_path_for_sep(rel_path, &cb.name, sep);
            let ambiguous_skip = could_be_skipped_in(a_dir, &cb.name) || !cb.is_traversable();
            let sub = self.walk_unmatched_dir(
                cb,
                self.to_tree,
                &child_rel,
                true,
                ambiguous_skip,
                next_collapsed_origin,
            );
            agg.has_coverage_flip |= sub.has_coverage_flip;
            agg.coverage_flipped_count += sub.coverage_flipped_count;
            agg.partial_coverage_count += sub.partial_coverage_count;
            agg.grouped_remainder_count += sub.grouped_remainder_count;
        }

        let has_skipped = a_dir.subtree_skipped_count > 0 || b_dir.subtree_skipped_count > 0;
        if !rel_path.is_empty() && has_skipped && !agg.has_coverage_flip {
            agg.partial_coverage_count += 1;
        }

        let alloc_delta =
            signed_delta(a_dir.subtree_allocated_bytes, b_dir.subtree_allocated_bytes);
        if !rel_path.is_empty() && !is_single_child_passthrough && alloc_delta != 0 {
            let (confidence, note) = if agg.has_coverage_flip {
                (
                    DiffConfidence::UncertainCoverageChanged,
                    Some(
                        "Subtree contains folder(s) whose scan access or skip status changed between snapshots."
                            .to_string(),
                    ),
                )
            } else if has_skipped {
                (
                    DiffConfidence::PartialCoverage,
                    Some(format!(
                        "Subtree contains skipped paths ({} in baseline → {} in newer snapshot).",
                        a_dir.subtree_skipped_count, b_dir.subtree_skipped_count
                    )),
                )
            } else {
                (DiffConfidence::Verified, None)
            };

            let item = FolderHotspotItem {
                relative_path: rel_path.to_string(),
                display_path: format_display_path(self.display_mount, rel_path),
                name: b_dir.name.clone(),
                collapsed_from_path: collapsed_from.map(str::to_string),
                change_kind: if alloc_delta > 0 {
                    DiffChangeKind::Grew
                } else {
                    DiffChangeKind::Shrank
                },
                confidence,
                confidence_note: note,
                from_allocated_bytes: Some(a_dir.subtree_allocated_bytes),
                to_allocated_bytes: Some(b_dir.subtree_allocated_bytes),
                allocated_delta_bytes: alloc_delta,
                logical_delta_bytes: signed_delta(
                    a_dir.subtree_logical_bytes,
                    b_dir.subtree_logical_bytes,
                ),
                files_count_delta: signed_delta(
                    a_dir.subtree_files_count,
                    b_dir.subtree_files_count,
                ),
                from_skipped_count: a_dir.subtree_skipped_count,
                to_skipped_count: b_dir.subtree_skipped_count,
            };

            if alloc_delta > 0 {
                self.growth_hotspots.push(item);
            } else {
                self.shrinkage_hotspots.push(item);
            }
        }

        agg
    }

    fn walk_unmatched_dir(
        &mut self,
        dir: &DirNode,
        tree: &ScanTreeIndex,
        rel_path: &str,
        is_added_side: bool,
        ambiguous_skip: bool,
        collapsed_from: Option<&str>,
    ) -> AlignedSubtreeStats {
        let grouped = count_grouped_dirs_recursive(dir, tree);

        if ambiguous_skip {
            if !is_added_side && dir.is_traversable() {
                self.newly_unreadable_folders_count += 1;
                self.newly_unreadable_baseline_bytes = self
                    .newly_unreadable_baseline_bytes
                    .saturating_add(dir.subtree_allocated_bytes);
            } else if is_added_side && dir.is_traversable() {
                self.newly_readable_folders_count += 1;
                self.newly_readable_target_bytes = self
                    .newly_readable_target_bytes
                    .saturating_add(dir.subtree_allocated_bytes);
            }
            let note = if is_added_side {
                "Folder appeared in newer snapshot, or was skipped/unreadable in baseline."
            } else {
                "Folder was absent or newly skipped/unreadable in newer snapshot."
            };
            let bytes = dir.is_traversable().then_some(dir.subtree_allocated_bytes);
            let delta = if is_added_side {
                signed_delta(0, bytes.unwrap_or(0))
            } else {
                signed_delta(bytes.unwrap_or(0), 0)
            };
            self.coverage_hotspots.push(FolderHotspotItem {
                relative_path: rel_path.to_string(),
                display_path: format_display_path(self.display_mount, rel_path),
                name: dir.name.clone(),
                collapsed_from_path: collapsed_from.map(str::to_string),
                change_kind: DiffChangeKind::CoverageChanged,
                confidence: DiffConfidence::UncertainCoverageChanged,
                confidence_note: Some(note.to_string()),
                from_allocated_bytes: if is_added_side { None } else { bytes },
                to_allocated_bytes: if is_added_side { bytes } else { None },
                allocated_delta_bytes: delta,
                logical_delta_bytes: if is_added_side {
                    signed_delta(0, dir.subtree_logical_bytes)
                } else {
                    signed_delta(dir.subtree_logical_bytes, 0)
                },
                files_count_delta: if is_added_side {
                    signed_delta(0, dir.subtree_files_count)
                } else {
                    signed_delta(dir.subtree_files_count, 0)
                },
                from_skipped_count: if is_added_side {
                    0
                } else {
                    dir.subtree_skipped_count
                },
                to_skipped_count: if is_added_side {
                    dir.subtree_skipped_count
                } else {
                    0
                },
            });
            return AlignedSubtreeStats {
                has_coverage_flip: true,
                coverage_flipped_count: 1,
                partial_coverage_count: 0,
                grouped_remainder_count: grouped,
            };
        }

        // Check single-child passthrough inside an added/removed folder chain
        let all_non_vanished_children: Vec<&DirNode> = dir
            .child_dir_ids
            .iter()
            .filter_map(|&cid| tree.dirs.get(cid as usize))
            .filter(|d| !d.vanished)
            .collect();
        let non_zero_or_skipped_children: Vec<&DirNode> = all_non_vanished_children
            .iter()
            .copied()
            .filter(|d| {
                d.subtree_allocated_bytes > 0 || !d.is_traversable() || d.subtree_skipped_count > 0
            })
            .collect();
        let own_alloc = direct_own_allocated(dir, tree);
        if own_alloc == 0
            && dir.direct_skipped_count == 0
            && non_zero_or_skipped_children.len() == 1
        {
            let only_child = non_zero_or_skipped_children[0];
            let sep = rel_sep_for_mount(self.display_mount);
            let child_rel = join_rel_path_for_sep(rel_path, &only_child.name, sep);
            let origin = collapsed_from.unwrap_or(rel_path);
            return self.walk_unmatched_dir(
                only_child,
                tree,
                &child_rel,
                is_added_side,
                !only_child.is_traversable(),
                Some(origin),
            );
        }

        if dir.subtree_allocated_bytes > 0 {
            let has_skip = dir.subtree_skipped_count > 0;
            let (confidence, note) = if has_skip {
                (
                    DiffConfidence::PartialCoverage,
                    Some(format!(
                        "Folder contains {} skipped path(s).",
                        dir.subtree_skipped_count
                    )),
                )
            } else {
                (DiffConfidence::Verified, None)
            };

            let alloc_delta = if is_added_side {
                signed_delta(0, dir.subtree_allocated_bytes)
            } else {
                signed_delta(dir.subtree_allocated_bytes, 0)
            };
            let item = FolderHotspotItem {
                relative_path: rel_path.to_string(),
                display_path: format_display_path(self.display_mount, rel_path),
                name: dir.name.clone(),
                collapsed_from_path: collapsed_from.map(str::to_string),
                change_kind: if is_added_side {
                    DiffChangeKind::Added
                } else {
                    DiffChangeKind::Removed
                },
                confidence,
                confidence_note: note,
                from_allocated_bytes: Some(if is_added_side {
                    0
                } else {
                    dir.subtree_allocated_bytes
                }),
                to_allocated_bytes: Some(if is_added_side {
                    dir.subtree_allocated_bytes
                } else {
                    0
                }),
                allocated_delta_bytes: alloc_delta,
                logical_delta_bytes: if is_added_side {
                    signed_delta(0, dir.subtree_logical_bytes)
                } else {
                    signed_delta(dir.subtree_logical_bytes, 0)
                },
                files_count_delta: if is_added_side {
                    signed_delta(0, dir.subtree_files_count)
                } else {
                    signed_delta(dir.subtree_files_count, 0)
                },
                from_skipped_count: if is_added_side {
                    0
                } else {
                    dir.subtree_skipped_count
                },
                to_skipped_count: if is_added_side {
                    dir.subtree_skipped_count
                } else {
                    0
                },
            };

            if is_added_side {
                self.growth_hotspots.push(item);
            } else {
                self.shrinkage_hotspots.push(item);
            }
        }

        AlignedSubtreeStats {
            has_coverage_flip: false,
            coverage_flipped_count: 0,
            partial_coverage_count: usize::from(dir.subtree_skipped_count > 0),
            grouped_remainder_count: grouped,
        }
    }
}

/// Remove ancestor hotspots when a descendant hotspot already accounts for >= 90% of the same
/// directional change, keeping the ranked culprit list focused on specific folders while preserving
/// full hierarchy inspection in `inspect_snapshot_diff_folder`.
fn deduplicate_nested_hotspots(
    mut items: Vec<FolderHotspotItem>,
    is_growth: bool,
) -> Vec<FolderHotspotItem> {
    items.sort_by(|a, b| {
        if is_growth {
            b.allocated_delta_bytes
                .cmp(&a.allocated_delta_bytes)
                .then_with(|| b.relative_path.len().cmp(&a.relative_path.len()))
                .then_with(|| {
                    a.relative_path
                        .to_lowercase()
                        .cmp(&b.relative_path.to_lowercase())
                })
        } else {
            a.allocated_delta_bytes
                .cmp(&b.allocated_delta_bytes)
                .then_with(|| b.relative_path.len().cmp(&a.relative_path.len()))
                .then_with(|| {
                    a.relative_path
                        .to_lowercase()
                        .cmp(&b.relative_path.to_lowercase())
                })
        }
    });

    // Prefer deeper specific folders if a parent's delta is almost entirely explained by one deeper item
    let mut suppressed_ancestors: HashSet<String> = HashSet::new();
    for i in 0..items.len() {
        for j in 0..items.len() {
            if i == j {
                continue;
            }
            let anc = &items[i];
            let desc = &items[j];
            let sep = if anc.display_path.starts_with('/') {
                '/'
            } else {
                '\\'
            };
            let anc_prefix = format!("{}{sep}", anc.relative_path.to_lowercase());
            if desc.relative_path.to_lowercase().starts_with(&anc_prefix) {
                let anc_abs = anc.allocated_delta_bytes.unsigned_abs();
                let desc_abs = desc.allocated_delta_bytes.unsigned_abs();
                if anc_abs > 0 && desc_abs.saturating_mul(10) >= anc_abs.saturating_mul(9) {
                    suppressed_ancestors.insert(anc.relative_path.clone());
                    break;
                }
            }
        }
    }

    items
        .into_iter()
        .filter(|it| !suppressed_ancestors.contains(&it.relative_path))
        .take(MAX_HOTSPOT_FOLDERS)
        .collect()
}

pub fn compare_snapshot_trees(
    from_snapshot: SnapshotSummary,
    from_tree: &ScanTreeIndex,
    to_snapshot: SnapshotSummary,
    to_tree: &ScanTreeIndex,
) -> AppResult<SnapshotComparisonOverview> {
    if from_snapshot.volume_id != to_snapshot.volume_id
        || from_tree.volume_id != to_tree.volume_id
        || from_snapshot.volume_id != from_tree.volume_id
    {
        return Err(AppError::IncompatibleSnapshot(
            "Snapshots belong to different volumes and cannot be compared.".into(),
        ));
    }
    if from_snapshot.snapshot_id == to_snapshot.snapshot_id {
        return Err(AppError::Validation(
            "Choose two distinct snapshots to compare.".into(),
        ));
    }
    if from_tree.dirs.is_empty() || to_tree.dirs.is_empty() {
        return Err(AppError::IncompatibleSnapshot(
            "One of the selected snapshots is missing its root directory tree.".into(),
        ));
    }

    let mount_point_changed = !from_snapshot
        .mount_point_at_scan
        .eq_ignore_ascii_case(&to_snapshot.mount_point_at_scan);

    let windows_total_delta_bytes = match (
        from_snapshot.volume_total_bytes_at_scan,
        to_snapshot.volume_total_bytes_at_scan,
    ) {
        (Some(t_a), Some(t_b)) => Some(signed_delta(t_a, t_b)),
        _ => None,
    };
    let partition_total_changed = windows_total_delta_bytes.map(|d| d != 0).unwrap_or(false);

    let windows_free_delta_bytes = match (
        from_snapshot.volume_free_bytes_at_scan,
        to_snapshot.volume_free_bytes_at_scan,
    ) {
        (Some(f_a), Some(f_b)) => Some(signed_delta(f_a, f_b)),
        _ => None,
    };

    let windows_used_delta_bytes = match (
        from_snapshot.volume_used_bytes_at_scan,
        to_snapshot.volume_used_bytes_at_scan,
    ) {
        (Some(u_a), Some(u_b)) => Some(signed_delta(u_a, u_b)),
        _ => None,
    };

    let scanned_allocated_delta_bytes = signed_delta(
        from_snapshot.scanned_allocated_bytes,
        to_snapshot.scanned_allocated_bytes,
    );
    let scanned_logical_delta_bytes = signed_delta(
        from_snapshot.scanned_logical_bytes,
        to_snapshot.scanned_logical_bytes,
    );
    let files_count_delta = signed_delta(from_snapshot.files_count, to_snapshot.files_count);
    let folders_count_delta = signed_delta(from_snapshot.folders_count, to_snapshot.folders_count);

    let (measurement_gap_bytes, measurement_gap_relation) = match windows_used_delta_bytes {
        Some(win_used_delta) => {
            let gap_i128 = (win_used_delta as i128) - (scanned_allocated_delta_bytes as i128);
            let gap = gap_i128.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            let rel = if gap > 0 {
                MeasurementGapRelation::WindowsHigherThanScanned
            } else if gap < 0 {
                MeasurementGapRelation::ScannedHigherThanWindows
            } else {
                MeasurementGapRelation::ExactMatch
            };
            (Some(gap), rel)
        }
        None => (None, MeasurementGapRelation::WindowsUnavailable),
    };

    let root_a = &from_tree.dirs[0];
    let root_b = &to_tree.dirs[0];
    let mut category_deltas: Vec<CategoryDeltaItem> = ALL_FILE_CATEGORIES
        .iter()
        .copied()
        .filter_map(|cat| {
            let sa = root_a.subtree_category_stats[cat.as_index()];
            let sb = root_b.subtree_category_stats[cat.as_index()];
            if sa.allocated_bytes == 0
                && sb.allocated_bytes == 0
                && sa.files_count == 0
                && sb.files_count == 0
            {
                return None;
            }
            Some(CategoryDeltaItem {
                category: cat,
                from_allocated_bytes: sa.allocated_bytes,
                to_allocated_bytes: sb.allocated_bytes,
                allocated_delta_bytes: signed_delta(sa.allocated_bytes, sb.allocated_bytes),
                from_files_count: sa.files_count,
                to_files_count: sb.files_count,
                files_count_delta: signed_delta(sa.files_count, sb.files_count),
            })
        })
        .collect();
    category_deltas.sort_by(|a, b| {
        b.allocated_delta_bytes
            .unsigned_abs()
            .cmp(&a.allocated_delta_bytes.unsigned_abs())
            .then_with(|| b.to_allocated_bytes.cmp(&a.to_allocated_bytes))
    });

    let mut collector = DiffCollector {
        from_tree,
        to_tree,
        display_mount: &to_snapshot.mount_point_at_scan,
        growth_hotspots: Vec::new(),
        shrinkage_hotspots: Vec::new(),
        coverage_hotspots: Vec::new(),
        newly_unreadable_folders_count: 0,
        newly_unreadable_baseline_bytes: 0,
        newly_readable_folders_count: 0,
        newly_readable_target_bytes: 0,
    };
    let stats = collector.walk_matched_dirs(0, 0, "", None);

    let top_growth_folders = deduplicate_nested_hotspots(collector.growth_hotspots, true);
    let top_shrinkage_folders = deduplicate_nested_hotspots(collector.shrinkage_hotspots, false);

    let mut coverage_changed_folders = collector.coverage_hotspots;
    coverage_changed_folders.sort_by(|a, b| {
        b.allocated_delta_bytes
            .unsigned_abs()
            .cmp(&a.allocated_delta_bytes.unsigned_abs())
            .then_with(|| {
                a.relative_path
                    .to_lowercase()
                    .cmp(&b.relative_path.to_lowercase())
            })
    });
    coverage_changed_folders.truncate(MAX_HOTSPOT_FOLDERS);

    let has_coverage_uncertainty = stats.has_coverage_flip
        || stats.coverage_flipped_count > 0
        || collector.newly_unreadable_folders_count > 0
        || collector.newly_readable_folders_count > 0
        || from_snapshot.skipped_total_count != to_snapshot.skipped_total_count;

    let coverage_summary = CoverageUncertaintySummary {
        from_skipped_total: from_snapshot.skipped_total_count,
        to_skipped_total: to_snapshot.skipped_total_count,
        coverage_flipped_folders_count: stats.coverage_flipped_count,
        newly_unreadable_folders_count: collector.newly_unreadable_folders_count,
        newly_unreadable_baseline_bytes: collector.newly_unreadable_baseline_bytes,
        newly_readable_folders_count: collector.newly_readable_folders_count,
        newly_readable_target_bytes: collector.newly_readable_target_bytes,
        partial_coverage_folders_count: stats.partial_coverage_count,
        grouped_remainder_folders_count: stats.grouped_remainder_count,
        rename_policy_note: RENAME_POLICY_NOTE.to_string(),
    };

    Ok(SnapshotComparisonOverview {
        volume_id: to_snapshot.volume_id.clone(),
        from_snapshot,
        to_snapshot,
        mount_point_changed,
        partition_total_changed,
        windows_free_delta_bytes,
        windows_used_delta_bytes,
        windows_total_delta_bytes,
        scanned_allocated_delta_bytes,
        scanned_logical_delta_bytes,
        files_count_delta,
        folders_count_delta,
        measurement_gap_bytes,
        measurement_gap_relation,
        has_coverage_uncertainty,
        coverage_summary,
        category_deltas,
        top_growth_folders,
        top_shrinkage_folders,
        coverage_changed_folders,
    })
}

struct ResolvedFolderSide<'a> {
    node: Option<&'a DirNode>,
    ancestor_ambiguous_skip: bool,
    canonical_segments: Vec<String>,
}

fn resolve_relative_folder<'a>(
    tree: &'a ScanTreeIndex,
    segments: &[&str],
) -> ResolvedFolderSide<'a> {
    if tree.dirs.is_empty() {
        return ResolvedFolderSide {
            node: None,
            ancestor_ambiguous_skip: true,
            canonical_segments: Vec::new(),
        };
    }

    let mut cur = &tree.dirs[0];
    let mut canonical = Vec::with_capacity(segments.len());
    for seg in segments {
        if !cur.is_traversable() {
            return ResolvedFolderSide {
                node: None,
                ancestor_ambiguous_skip: true,
                canonical_segments: canonical,
            };
        }

        let children: Vec<&DirNode> = cur
            .child_dir_ids
            .iter()
            .filter_map(|&cid| tree.dirs.get(cid as usize))
            .filter(|d| !d.vanished)
            .collect();

        let exact = children.iter().copied().find(|d| d.name == *seg);
        let allow_fold = allow_case_fold_for_mount(&tree.mount_point);
        let found = exact.or_else(|| {
            if !allow_fold {
                return None;
            }
            let folded = seg.to_lowercase();
            let mut matches = children
                .iter()
                .copied()
                .filter(|d| d.name.to_lowercase() == folded);
            let first = matches.next()?;
            if matches.next().is_none() {
                Some(first)
            } else {
                None
            }
        });

        match found {
            Some(next_dir) => {
                canonical.push(next_dir.name.clone());
                cur = next_dir;
            }
            None => {
                let ambig = could_be_skipped_in(cur, seg);
                return ResolvedFolderSide {
                    node: None,
                    ancestor_ambiguous_skip: ambig,
                    canonical_segments: canonical,
                };
            }
        }
    }

    ResolvedFolderSide {
        node: Some(cur),
        ancestor_ambiguous_skip: false,
        canonical_segments: canonical,
    }
}

fn normalize_rel_segments(raw_path: &str) -> Vec<&str> {
    raw_path
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn inspect_snapshot_diff_folder(
    from_snapshot: &SnapshotSummary,
    from_tree: &ScanTreeIndex,
    to_snapshot: &SnapshotSummary,
    to_tree: &ScanTreeIndex,
    req: &DetectiveFolderInspectorRequest,
) -> AppResult<DetectiveFolderInspectorResponse> {
    if from_snapshot.volume_id != to_snapshot.volume_id
        || from_tree.volume_id != to_tree.volume_id
        || from_snapshot.volume_id != req.volume_id
    {
        return Err(AppError::IncompatibleSnapshot(
            "Snapshots do not match the requested volume.".into(),
        ));
    }

    let raw_segments = normalize_rel_segments(&req.relative_path);
    let side_a = resolve_relative_folder(from_tree, &raw_segments);
    let side_b = resolve_relative_folder(to_tree, &raw_segments);

    if side_a.node.is_none() && side_b.node.is_none() {
        return Err(AppError::Validation(format!(
            "Folder '{}' was not found in either snapshot.",
            req.relative_path
        )));
    }

    let canonical_segments: Vec<String> = if side_b.node.is_some() {
        side_b.canonical_segments.clone()
    } else {
        side_a.canonical_segments.clone()
    };
    let sep = rel_sep_for_mount(&to_snapshot.mount_point_at_scan);
    let sep_str = if sep == '/' { "/" } else { "\\" };
    let current_rel = canonical_segments.join(sep_str);
    let parent_rel = if canonical_segments.is_empty() {
        None
    } else {
        Some(canonical_segments[..canonical_segments.len() - 1].join(sep_str))
    };

    let root_label =
        if crate::domain::platform::is_posix_rooted_str(&to_snapshot.mount_point_at_scan) {
            if to_snapshot.mount_point_at_scan == "/" {
                "/".to_string()
            } else {
                to_snapshot
                    .mount_point_at_scan
                    .trim_end_matches('/')
                    .to_string()
            }
        } else if to_snapshot.mount_point_at_scan.ends_with('\\') {
            to_snapshot.mount_point_at_scan.clone()
        } else {
            format!("{}\\", to_snapshot.mount_point_at_scan)
        };
    let mut breadcrumbs = Vec::with_capacity(canonical_segments.len() + 1);
    breadcrumbs.push(DiffBreadcrumbSegment {
        relative_path: String::new(),
        label: root_label.clone(),
    });
    let mut running_rel = String::new();
    for seg in &canonical_segments {
        running_rel = join_rel_path_for_sep(&running_rel, seg, sep);
        breadcrumbs.push(DiffBreadcrumbSegment {
            relative_path: running_rel.clone(),
            label: seg.clone(),
        });
    }

    let a_dir = side_a.node;
    let b_dir = side_b.node;
    let a_ok = a_dir.map(DirNode::is_traversable).unwrap_or(false);
    let b_ok = b_dir.map(DirNode::is_traversable).unwrap_or(false);

    let folder_ambiguous = side_a.ancestor_ambiguous_skip
        || side_b.ancestor_ambiguous_skip
        || (a_dir.is_some() && !a_ok)
        || (b_dir.is_some() && !b_ok);

    let (folder_confidence, folder_confidence_note) = if folder_ambiguous {
        (
            DiffConfidence::UncertainCoverageChanged,
            Some(
                "This folder (or an ancestor) was skipped or unreadable in one of the snapshots."
                    .to_string(),
            ),
        )
    } else if a_dir.map(|d| d.omitted_files_count > 0).unwrap_or(false)
        || b_dir.map(|d| d.omitted_files_count > 0).unwrap_or(false)
    {
        (
            DiffConfidence::UncertainGroupedFiles,
            Some(
                "Folder totals are exact, but individual smaller files beyond the top 200 were grouped."
                    .to_string(),
            ),
        )
    } else if a_dir.map(|d| d.subtree_skipped_count > 0).unwrap_or(false)
        || b_dir.map(|d| d.subtree_skipped_count > 0).unwrap_or(false)
    {
        (
            DiffConfidence::PartialCoverage,
            Some("Subtree contains restricted or reparse-skipped paths.".to_string()),
        )
    } else {
        (DiffConfidence::Verified, None)
    };

    let mut rows: Vec<DetectiveDiffRow> = Vec::new();
    let mut unchanged_items_hidden = 0usize;

    // 1. Child Directory Rows
    let a_children: Vec<&DirNode> = a_dir
        .filter(|d| d.is_traversable())
        .map(|d| {
            d.child_dir_ids
                .iter()
                .filter_map(|&cid| from_tree.dirs.get(cid as usize))
                .filter(|c| !c.vanished)
                .collect()
        })
        .unwrap_or_default();
    let b_children: Vec<&DirNode> = b_dir
        .filter(|d| d.is_traversable())
        .map(|d| {
            d.child_dir_ids
                .iter()
                .filter_map(|&cid| to_tree.dirs.get(cid as usize))
                .filter(|c| !c.vanished)
                .collect()
        })
        .unwrap_or_default();

    let allow_fold = allow_case_fold_for_mount(&to_snapshot.mount_point_at_scan);
    let dir_pairs = pair_names(
        &a_children,
        &b_children,
        allow_fold,
        |d| &d.name,
        |d| &d.name,
    );

    for &(li, ri) in &dir_pairs.matched {
        let ca = a_children[li];
        let cb = b_children[ri];
        let child_rel = join_rel_path_for_sep(&current_rel, &cb.name, sep);
        let ca_ok = ca.is_traversable();
        let cb_ok = cb.is_traversable();

        if ca_ok != cb_ok {
            let note = if !ca_ok {
                "Was unreadable/skipped in baseline; readable in newer snapshot."
            } else {
                "Was readable in baseline; unreadable/skipped in newer snapshot."
            };
            rows.push(DetectiveDiffRow {
                key: format!("dir:{child_rel}"),
                name: cb.name.clone(),
                relative_path: cb_ok.then_some(child_rel),
                kind: DetectiveDiffRowKind::Directory,
                category: None,
                change_kind: DiffChangeKind::CoverageChanged,
                confidence: DiffConfidence::UncertainCoverageChanged,
                evidence_note: Some(note.to_string()),
                from_allocated_bytes: ca_ok.then_some(ca.subtree_allocated_bytes),
                to_allocated_bytes: cb_ok.then_some(cb.subtree_allocated_bytes),
                allocated_delta_bytes: signed_delta(
                    if ca_ok { ca.subtree_allocated_bytes } else { 0 },
                    if cb_ok { cb.subtree_allocated_bytes } else { 0 },
                ),
                logical_delta_bytes: signed_delta(
                    if ca_ok { ca.subtree_logical_bytes } else { 0 },
                    if cb_ok { cb.subtree_logical_bytes } else { 0 },
                ),
                from_files_count: ca_ok.then_some(ca.subtree_files_count),
                to_files_count: cb_ok.then_some(cb.subtree_files_count),
                from_skipped_count: ca.subtree_skipped_count,
                to_skipped_count: cb.subtree_skipped_count,
            });
            continue;
        }

        if !ca_ok && !cb_ok {
            unchanged_items_hidden += 1;
            continue;
        }

        if ca.subtree_allocated_bytes == cb.subtree_allocated_bytes
            && ca.subtree_logical_bytes == cb.subtree_logical_bytes
            && ca.subtree_files_count == cb.subtree_files_count
            && ca.subtree_skipped_count == cb.subtree_skipped_count
        {
            unchanged_items_hidden += 1;
            continue;
        }

        let delta = signed_delta(ca.subtree_allocated_bytes, cb.subtree_allocated_bytes);
        let has_skip = ca.subtree_skipped_count > 0 || cb.subtree_skipped_count > 0;
        let (conf, note) = if has_skip {
            (
                DiffConfidence::PartialCoverage,
                Some(format!(
                    "Subtree skipped paths: {} → {}.",
                    ca.subtree_skipped_count, cb.subtree_skipped_count
                )),
            )
        } else {
            (DiffConfidence::Verified, None)
        };
        let change_kind = if delta > 0 {
            DiffChangeKind::Grew
        } else if delta < 0 {
            DiffChangeKind::Shrank
        } else if ca.subtree_skipped_count != cb.subtree_skipped_count {
            DiffChangeKind::CoverageChanged
        } else if cb.subtree_logical_bytes >= ca.subtree_logical_bytes {
            DiffChangeKind::Grew
        } else {
            DiffChangeKind::Shrank
        };

        rows.push(DetectiveDiffRow {
            key: format!("dir:{child_rel}"),
            name: cb.name.clone(),
            relative_path: Some(child_rel),
            kind: DetectiveDiffRowKind::Directory,
            category: None,
            change_kind,
            confidence: conf,
            evidence_note: note,
            from_allocated_bytes: Some(ca.subtree_allocated_bytes),
            to_allocated_bytes: Some(cb.subtree_allocated_bytes),
            allocated_delta_bytes: delta,
            logical_delta_bytes: signed_delta(ca.subtree_logical_bytes, cb.subtree_logical_bytes),
            from_files_count: Some(ca.subtree_files_count),
            to_files_count: Some(cb.subtree_files_count),
            from_skipped_count: ca.subtree_skipped_count,
            to_skipped_count: cb.subtree_skipped_count,
        });
    }

    for &ri in &dir_pairs.only_right {
        let cb = b_children[ri];
        let child_rel = join_rel_path_for_sep(&current_rel, &cb.name, sep);
        let ambig = folder_ambiguous
            || !cb.is_traversable()
            || a_dir
                .map(|da| could_be_skipped_in(da, &cb.name))
                .unwrap_or(false);
        let (change_kind, conf, note, from_alloc) = if ambig {
            (
                DiffChangeKind::CoverageChanged,
                DiffConfidence::UncertainCoverageChanged,
                Some("Folder may have been skipped or unreadable in baseline.".to_string()),
                None,
            )
        } else if cb.subtree_skipped_count > 0 {
            (
                DiffChangeKind::Added,
                DiffConfidence::PartialCoverage,
                Some(format!(
                    "Added folder contains {} skipped path(s).",
                    cb.subtree_skipped_count
                )),
                Some(0),
            )
        } else {
            (
                DiffChangeKind::Added,
                DiffConfidence::Verified,
                Some("Folder did not exist in baseline.".to_string()),
                Some(0),
            )
        };
        let to_alloc = cb.is_traversable().then_some(cb.subtree_allocated_bytes);
        rows.push(DetectiveDiffRow {
            key: format!("dir:{child_rel}"),
            name: cb.name.clone(),
            relative_path: cb.is_traversable().then_some(child_rel),
            kind: DetectiveDiffRowKind::Directory,
            category: None,
            change_kind,
            confidence: conf,
            evidence_note: note,
            from_allocated_bytes: from_alloc,
            to_allocated_bytes: to_alloc,
            allocated_delta_bytes: signed_delta(0, to_alloc.unwrap_or(0)),
            logical_delta_bytes: signed_delta(0, cb.subtree_logical_bytes),
            from_files_count: from_alloc.map(|_| 0),
            to_files_count: cb.is_traversable().then_some(cb.subtree_files_count),
            from_skipped_count: 0,
            to_skipped_count: cb.subtree_skipped_count,
        });
    }

    for &li in &dir_pairs.only_left {
        let ca = a_children[li];
        let child_rel = join_rel_path_for_sep(&current_rel, &ca.name, sep);
        let ambig = folder_ambiguous
            || !ca.is_traversable()
            || b_dir
                .map(|db| could_be_skipped_in(db, &ca.name))
                .unwrap_or(false);
        let (change_kind, conf, note, to_alloc) = if ambig {
            (
                DiffChangeKind::CoverageChanged,
                DiffConfidence::UncertainCoverageChanged,
                Some("Folder may be skipped or unreadable in newer snapshot.".to_string()),
                None,
            )
        } else if ca.subtree_skipped_count > 0 {
            (
                DiffChangeKind::Removed,
                DiffConfidence::PartialCoverage,
                Some(format!(
                    "Removed folder contained {} skipped path(s) in baseline.",
                    ca.subtree_skipped_count
                )),
                Some(0),
            )
        } else {
            (
                DiffChangeKind::Removed,
                DiffConfidence::Verified,
                Some("Folder is no longer present in newer snapshot.".to_string()),
                Some(0),
            )
        };
        let from_alloc = ca.is_traversable().then_some(ca.subtree_allocated_bytes);
        rows.push(DetectiveDiffRow {
            key: format!("dir:{child_rel}"),
            name: ca.name.clone(),
            relative_path: ca.is_traversable().then_some(child_rel),
            kind: DetectiveDiffRowKind::Directory,
            category: None,
            change_kind,
            confidence: conf,
            evidence_note: note,
            from_allocated_bytes: from_alloc,
            to_allocated_bytes: to_alloc,
            allocated_delta_bytes: signed_delta(from_alloc.unwrap_or(0), 0),
            logical_delta_bytes: signed_delta(ca.subtree_logical_bytes, 0),
            from_files_count: ca.is_traversable().then_some(ca.subtree_files_count),
            to_files_count: to_alloc.map(|_| 0),
            from_skipped_count: ca.subtree_skipped_count,
            to_skipped_count: 0,
        });
    }

    // 2. Direct File Rows (strictly honoring top-200 grouping & skip coverage)
    let empty_files: &[DirectFileRecord] = &[];
    let a_files = a_dir
        .filter(|d| d.is_traversable())
        .map(|d| d.direct_files.as_slice())
        .unwrap_or(empty_files);
    let b_files = b_dir
        .filter(|d| d.is_traversable())
        .map(|d| d.direct_files.as_slice())
        .unwrap_or(empty_files);

    let file_pairs = pair_names(a_files, b_files, allow_fold, |f| &f.name, |f| &f.name);

    for &(li, ri) in &file_pairs.matched {
        let fa = &a_files[li];
        let fb = &b_files[ri];
        if fa.allocated_bytes == fb.allocated_bytes && fa.logical_bytes == fb.logical_bytes {
            unchanged_items_hidden += 1;
            continue;
        }
        let alloc_delta = signed_delta(fa.allocated_bytes, fb.allocated_bytes);
        let change_kind =
            if alloc_delta > 0 || (alloc_delta == 0 && fb.logical_bytes >= fa.logical_bytes) {
                DiffChangeKind::Grew
            } else {
                DiffChangeKind::Shrank
            };
        rows.push(DetectiveDiffRow {
            key: format!("file:{}", fb.name),
            name: fb.name.clone(),
            relative_path: None,
            kind: DetectiveDiffRowKind::File,
            category: Some(fb.category),
            change_kind,
            confidence: DiffConfidence::Verified,
            evidence_note: Some("Observed directly at this path in both snapshots.".to_string()),
            from_allocated_bytes: Some(fa.allocated_bytes),
            to_allocated_bytes: Some(fb.allocated_bytes),
            allocated_delta_bytes: alloc_delta,
            logical_delta_bytes: signed_delta(fa.logical_bytes, fb.logical_bytes),
            from_files_count: Some(1),
            to_files_count: Some(1),
            from_skipped_count: 0,
            to_skipped_count: 0,
        });
    }

    for &ri in &file_pairs.only_right {
        let fb = &b_files[ri];
        let (change_kind, conf, note, from_alloc) = match a_dir {
            None => {
                if folder_ambiguous {
                    (
                        DiffChangeKind::CoverageChanged,
                        DiffConfidence::UncertainCoverageChanged,
                        Some("Parent folder coverage was uncertain in baseline.".to_string()),
                        None,
                    )
                } else {
                    (
                        DiffChangeKind::Added,
                        DiffConfidence::Verified,
                        Some("Inside a folder newly added since baseline.".to_string()),
                        Some(0),
                    )
                }
            }
            Some(da) => {
                if !da.is_traversable() || could_be_skipped_in(da, &fb.name) {
                    (
                        DiffChangeKind::CoverageChanged,
                        DiffConfidence::UncertainCoverageChanged,
                        Some("File or folder was skipped/unreadable in baseline.".to_string()),
                        None,
                    )
                } else if da.omitted_files_count > 0 {
                    (
                        DiffChangeKind::UncertainGroupedMembership,
                        DiffConfidence::UncertainGroupedFiles,
                        Some(format!(
                            "Baseline folder grouped {} smaller files; this file may have existed in that grouped remainder rather than being newly added.",
                            da.omitted_files_count
                        )),
                        None,
                    )
                } else {
                    (
                        DiffChangeKind::Added,
                        DiffConfidence::Verified,
                        Some(
                            "Baseline folder was completely indexed; path is newly present."
                                .to_string(),
                        ),
                        Some(0),
                    )
                }
            }
        };

        rows.push(DetectiveDiffRow {
            key: format!("file:{}", fb.name),
            name: fb.name.clone(),
            relative_path: None,
            kind: DetectiveDiffRowKind::File,
            category: Some(fb.category),
            change_kind,
            confidence: conf,
            evidence_note: note,
            from_allocated_bytes: from_alloc,
            to_allocated_bytes: Some(fb.allocated_bytes),
            allocated_delta_bytes: signed_delta(0, fb.allocated_bytes),
            logical_delta_bytes: signed_delta(0, fb.logical_bytes),
            from_files_count: from_alloc.map(|_| 0),
            to_files_count: Some(1),
            from_skipped_count: 0,
            to_skipped_count: 0,
        });
    }

    for &li in &file_pairs.only_left {
        let fa = &a_files[li];
        let (change_kind, conf, note, to_alloc) = match b_dir {
            None => {
                if folder_ambiguous {
                    (
                        DiffChangeKind::CoverageChanged,
                        DiffConfidence::UncertainCoverageChanged,
                        Some("Parent folder coverage is uncertain in newer snapshot.".to_string()),
                        None,
                    )
                } else {
                    (
                        DiffChangeKind::Removed,
                        DiffConfidence::Verified,
                        Some("Parent folder was removed since baseline.".to_string()),
                        Some(0),
                    )
                }
            }
            Some(db) => {
                if !db.is_traversable() || could_be_skipped_in(db, &fa.name) {
                    (
                        DiffChangeKind::CoverageChanged,
                        DiffConfidence::UncertainCoverageChanged,
                        Some("File or folder is skipped/unreadable in newer snapshot.".to_string()),
                        None,
                    )
                } else if db.omitted_files_count > 0 {
                    (
                        DiffChangeKind::UncertainGroupedMembership,
                        DiffConfidence::UncertainGroupedFiles,
                        Some(format!(
                            "Newer folder grouped {} smaller files; this file may still exist in that grouped remainder rather than being deleted.",
                            db.omitted_files_count
                        )),
                        None,
                    )
                } else {
                    (
                        DiffChangeKind::Removed,
                        DiffConfidence::Verified,
                        Some(
                            "Newer folder was completely indexed; path is no longer present."
                                .to_string(),
                        ),
                        Some(0),
                    )
                }
            }
        };

        rows.push(DetectiveDiffRow {
            key: format!("file:{}", fa.name),
            name: fa.name.clone(),
            relative_path: None,
            kind: DetectiveDiffRowKind::File,
            category: Some(fa.category),
            change_kind,
            confidence: conf,
            evidence_note: note,
            from_allocated_bytes: Some(fa.allocated_bytes),
            to_allocated_bytes: to_alloc,
            allocated_delta_bytes: signed_delta(fa.allocated_bytes, 0),
            logical_delta_bytes: signed_delta(fa.logical_bytes, 0),
            from_files_count: Some(1),
            to_files_count: to_alloc.map(|_| 0),
            from_skipped_count: 0,
            to_skipped_count: 0,
        });
    }

    // 3. Explicit Grouped Smaller-Files Remainder Delta Row
    let from_omitted_count = a_dir.map(|d| d.omitted_files_count).unwrap_or(0);
    let to_omitted_count = b_dir.map(|d| d.omitted_files_count).unwrap_or(0);
    let from_omitted_alloc = a_dir.map(|d| d.omitted_allocated_bytes).unwrap_or(0);
    let to_omitted_alloc = b_dir.map(|d| d.omitted_allocated_bytes).unwrap_or(0);
    let from_omitted_logic = a_dir.map(|d| d.omitted_logical_bytes).unwrap_or(0);
    let to_omitted_logic = b_dir.map(|d| d.omitted_logical_bytes).unwrap_or(0);

    if (from_omitted_count > 0 || to_omitted_count > 0)
        && (from_omitted_alloc != to_omitted_alloc || from_omitted_count != to_omitted_count)
    {
        rows.push(DetectiveDiffRow {
            key: "grouped-remainder".to_string(),
            name: "Grouped smaller files (>200-file folder remainder)".to_string(),
            relative_path: None,
            kind: DetectiveDiffRowKind::GroupedRemainder,
            category: None,
            change_kind: DiffChangeKind::GroupedRemainderChanged,
            confidence: DiffConfidence::UncertainGroupedFiles,
            evidence_note: Some(format!(
                "Aggregate of smaller direct files beyond the top-200 cap ({from_omitted_count} files → {to_omitted_count} files)."
            )),
            from_allocated_bytes: Some(from_omitted_alloc),
            to_allocated_bytes: Some(to_omitted_alloc),
            allocated_delta_bytes: signed_delta(from_omitted_alloc, to_omitted_alloc),
            logical_delta_bytes: signed_delta(from_omitted_logic, to_omitted_logic),
            from_files_count: Some(from_omitted_count),
            to_files_count: Some(to_omitted_count),
            from_skipped_count: 0,
            to_skipped_count: 0,
        });
    }

    // Sort rows deterministically according to req.sort_field
    rows.sort_by(|a, b| match req.sort_field {
        DetectiveDiffSortField::GrowthDesc => b
            .allocated_delta_bytes
            .cmp(&a.allocated_delta_bytes)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        DetectiveDiffSortField::ShrinkageAsc => a
            .allocated_delta_bytes
            .cmp(&b.allocated_delta_bytes)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        DetectiveDiffSortField::AbsDeltaDesc => b
            .allocated_delta_bytes
            .unsigned_abs()
            .cmp(&a.allocated_delta_bytes.unsigned_abs())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        DetectiveDiffSortField::NameAsc => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    let total_changed_items = rows.len();
    let limit = req.limit.clamp(1, 500);
    let safe_offset = req.offset.min(total_changed_items);
    let end = safe_offset.saturating_add(limit).min(total_changed_items);
    let paged_items = rows[safe_offset..end].to_vec();

    let from_alloc = a_dir.and_then(|d| d.is_traversable().then_some(d.subtree_allocated_bytes));
    let to_alloc = b_dir.and_then(|d| d.is_traversable().then_some(d.subtree_allocated_bytes));
    let alloc_delta = signed_delta(from_alloc.unwrap_or(0), to_alloc.unwrap_or(0));

    Ok(DetectiveFolderInspectorResponse {
        volume_id: req.volume_id.clone(),
        from_snapshot_id: from_snapshot.snapshot_id.clone(),
        to_snapshot_id: to_snapshot.snapshot_id.clone(),
        current_relative_path: current_rel.clone(),
        parent_relative_path: parent_rel,
        display_path: format_display_path(&to_snapshot.mount_point_at_scan, &current_rel),
        breadcrumbs,
        folder_confidence,
        folder_confidence_note,
        from_allocated_bytes: from_alloc,
        to_allocated_bytes: to_alloc,
        allocated_delta_bytes: alloc_delta,
        from_omitted_files_count: from_omitted_count,
        to_omitted_files_count: to_omitted_count,
        items: paged_items,
        total_changed_items,
        unchanged_items_hidden,
        offset: safe_offset,
        limit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{scans_repo, snapshots_repo, trees_repo, volumes_repo, Database};
    use crate::domain::detective::{
        DetectiveDiffSortField, DetectiveFolderInspectorRequest, MeasurementGapRelation,
        SnapshotCaptureMode,
    };
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind, VolumeInfo,
        VolumeStatus,
    };
    use crate::domain::scan::ScanOutcome;
    use crate::platform::fs_reader::{
        DirReadError, FileAllocError, FileSizingStrategy, FsEntryReader, RawDirEntry,
        ScannedNodeKind,
    };
    use crate::scanner::{execute_volume_scan, ScanJobConfig};
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct Phase04FixtureReader {
        phase: u8,
        cancel_mid_scan: Option<Arc<AtomicBool>>,
    }

    impl FsEntryReader for Phase04FixtureReader {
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
            let s = dir.to_string_lossy().replace('/', "\\");
            let trimmed = s.trim_end_matches('\\');

            // Root of E:\ (Scan 1) or F:\ (Scan 2 — reassigned drive letter, same stable volume_id!)
            if trimmed == "E:" || trimmed == "F:" {
                for name in [
                    "alpha",
                    "beta_shrink",
                    "gamma_many",
                    "delta_locked",
                    "epsilon_later_locked",
                ] {
                    if !on_entry(RawDirEntry {
                        name: OsString::from(name),
                        kind: ScannedNodeKind::Directory,
                    }) {
                        return Ok(());
                    }
                }
                if let Some(cancel) = &self.cancel_mid_scan {
                    cancel.store(true, Ordering::Relaxed);
                }
                return Ok(());
            }

            if trimmed.ends_with("\\alpha") {
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("sub_grow"),
                    kind: ScannedNodeKind::Directory,
                });
                return Ok(());
            }

            if trimmed.ends_with("\\alpha\\sub_grow") {
                let log_bytes = if self.phase == 1 { 40_960 } else { 122_880 };
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("log.bin"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: log_bytes,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("keep.txt"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: 4_096,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                if self.phase == 2 {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("new_dump.dmp"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 40_960,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                }
                return Ok(());
            }

            if trimmed.ends_with("\\beta_shrink") {
                if self.phase == 1 {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("old_archive.zip"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 163_840,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("same_size_before.bin"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 12_288,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                } else {
                    // Identical byte size at a new path -> must NOT be guessed as Renamed!
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("same_size_after.bin"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 12_288,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                }
                return Ok(());
            }

            if trimmed.ends_with("\\gamma_many") {
                // 205 large files in phase 1, 195 in phase 2; 5 tiny files unchanged in both!
                // In phase 2, tiny_0..tiny_4 enter top-200 purely because 10 large files were deleted.
                let large_count = if self.phase == 1 { 205 } else { 195 };
                for idx in 0..large_count {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from(format!("chunk_{idx:03}.pak")),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 16_384,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                }
                for idx in 0..5 {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from(format!("tiny_{idx}.cfg")),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 4_096,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                }
                return Ok(());
            }

            if trimmed.ends_with("\\delta_locked") {
                if self.phase == 1 {
                    return Err(DirReadError::AccessDenied("Win32 error 5".into()));
                }
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("unlocked_data.db"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: 32_768,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                return Ok(());
            }

            if trimmed.ends_with("\\epsilon_later_locked") {
                if self.phase == 1 {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("secret.dat"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 24_576,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                    return Ok(());
                }
                return Err(DirReadError::AccessDenied("Win32 error 5".into()));
            }

            Ok(())
        }

        fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
            Ok(0)
        }
    }

    #[test]
    fn two_scan_fixture_verifies_growth_shrinkage_coverage_flips_grouped_files_and_cancellation_safety(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("gravity_p04_fixture.db")).expect("open db");
        let vol_id = "vol:{77770000-8888-9999-aaaa-bbbbccccdddd}";

        let total_win = 100_000_000u64;
        let free_scan_1 = 60_000_000u64; // used_1 = 40,000,000
        let free_scan_2 = 59_000_000u64; // used_2 = 41,000,000 -> Windows free delta = -1,000,000, used delta = +1,000,000

        // Seed volume at E:\
        let vol_e = VolumeInfo {
            volume_id: vol_id.into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("E".into()),
            mount_point: "E:\\".into(),
            label: Some("PortableSSD".into()),
            display_name: format_display_name(Some("PortableSSD"), Some("E"), DriveType::Removable),
            file_system: Some("NTFS".into()),
            drive_type: DriveType::Removable,
            is_removable: true,
            status: VolumeStatus::Ready,
            capacity: compute_volume_wide_capacity(
                total_win,
                free_scan_1,
                free_scan_1,
                Some(total_win),
            ),
            caller_available_free_bytes: Some(free_scan_1),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-05T10:00:00.000Z".into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        };
        db.with_conn(|conn| volumes_repo::upsert_volumes(conn, &[vol_e]))
            .expect("seed E:");

        // Scan 1 (Baseline on E:\)
        let out_1 = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-fix-1".into(),
                volume_id: vol_id.into(),
                mount_point: PathBuf::from(r"E:\"),
                is_removable: true,
                worker_threads_override: Some(2),
            },
            Arc::new(Phase04FixtureReader {
                phase: 1,
                cancel_mid_scan: None,
            }),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(total_win, free_scan_1, free_scan_1, Some(total_win)),
            |_ev| {},
        );
        assert_eq!(out_1.summary.outcome, ScanOutcome::Partial);
        let tree_1 = out_1.tree_index.expect("tree 1");
        let enc_1 = tree_1.encode_compressed_binary().expect("enc 1");

        let snap_1 = db
            .with_conn(|conn| {
                scans_repo::insert_scan_summary(conn, &out_1.summary)?;
                trees_repo::upsert_encoded_latest_scan_tree(
                    conn,
                    vol_id,
                    &out_1.summary.scan_id,
                    &enc_1,
                )?;
                snapshots_repo::save_snapshot_from_scan(
                    conn,
                    vol_id,
                    &out_1.summary.scan_id,
                    Some("Morning Baseline"),
                    true,
                    SnapshotCaptureMode::ManualBaseline,
                )
            })
            .expect("save baseline");
        assert!(snap_1.is_baseline);

        // Scan 2 (Later scan after USB drive reassigned to F:\!)
        let mut out_2 = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-fix-2".into(),
                volume_id: vol_id.into(),
                mount_point: PathBuf::from(r"F:\"),
                is_removable: true,
                worker_threads_override: Some(2),
            },
            Arc::new(Phase04FixtureReader {
                phase: 2,
                cancel_mid_scan: None,
            }),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(total_win, free_scan_2, free_scan_2, Some(total_win)),
            |_ev| {},
        );
        out_2.summary.finished_at = "2026-12-05T14:00:00.000Z".into();
        let tree_2 = out_2.tree_index.expect("tree 2");
        let enc_2 = tree_2.encode_compressed_binary().expect("enc 2");

        let snap_2 = db
            .with_conn(|conn| {
                scans_repo::insert_scan_summary(conn, &out_2.summary)?;
                trees_repo::upsert_encoded_latest_scan_tree(
                    conn,
                    vol_id,
                    &out_2.summary.scan_id,
                    &enc_2,
                )?;
                snapshots_repo::save_snapshot_from_scan(
                    conn,
                    vol_id,
                    &out_2.summary.scan_id,
                    None,
                    false,
                    SnapshotCaptureMode::AutoAfterBaseline,
                )
            })
            .expect("save target snapshot");

        // Cancelled Scan 3 later must leave snap_1 and snap_2 completely untouched
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let out_cancelled = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-fix-3-cancelled".into(),
                volume_id: vol_id.into(),
                mount_point: PathBuf::from(r"F:\"),
                is_removable: true,
                worker_threads_override: Some(1),
            },
            Arc::new(Phase04FixtureReader {
                phase: 2,
                cancel_mid_scan: Some(Arc::clone(&cancel_flag)),
            }),
            cancel_flag,
            || None,
            |_ev| {},
        );
        assert_eq!(out_cancelled.summary.outcome, ScanOutcome::Cancelled);
        db.with_conn(|conn| {
            scans_repo::insert_scan_summary(conn, &out_cancelled.summary)?;
            let snaps = snapshots_repo::list_volume_snapshots(conn, vol_id)?;
            assert_eq!(snaps.len(), 2);
            Ok(())
        })
        .expect("cancelled scan leaves snapshots intact");

        // Compare Snapshot 1 -> Snapshot 2
        let overview = compare_snapshot_trees(snap_1.clone(), &tree_1, snap_2.clone(), &tree_2)
            .expect("compare snapshots");

        assert!(overview.mount_point_changed);
        assert!(!overview.partition_total_changed);
        assert_eq!(overview.windows_free_delta_bytes, Some(-1_000_000));
        assert_eq!(overview.windows_used_delta_bytes, Some(1_000_000));

        // Exact scanned allocated delta:
        // alpha\sub_grow: +81,920 (log.bin) + 40,960 (new_dump.dmp) = +122,880
        // beta_shrink: -163,840 (old_archive.zip deleted; same_size_before -12,288 + same_size_after +12,288 = 0)
        // gamma_many: -10 * 16,384 = -163,840
        // delta_locked: 0 -> +32,768 (+32,768)
        // epsilon_later_locked: 24,576 -> 0 (-24,576)
        // Net scanned delta = +122,880 - 163,840 - 163,840 + 32,768 - 24,576 = -196,608
        assert_eq!(overview.scanned_allocated_delta_bytes, -196_608);
        assert_eq!(overview.measurement_gap_bytes, Some(1_000_000 - (-196_608)));
        assert_eq!(
            overview.measurement_gap_relation,
            MeasurementGapRelation::WindowsHigherThanScanned
        );
        assert!(overview.has_coverage_uncertainty);
        assert_eq!(overview.coverage_summary.newly_unreadable_folders_count, 1);
        assert_eq!(
            overview.coverage_summary.newly_unreadable_baseline_bytes,
            24_576
        );
        assert_eq!(overview.coverage_summary.newly_readable_folders_count, 1);
        assert_eq!(
            overview.coverage_summary.newly_readable_target_bytes,
            32_768
        );

        // Single-child wrapper `alpha` collapsed -> `alpha\sub_grow` is top growth culprit (+122,880 B)!
        assert_eq!(overview.top_growth_folders.len(), 1);
        assert_eq!(
            overview.top_growth_folders[0].relative_path,
            r"alpha\sub_grow"
        );
        assert_eq!(
            overview.top_growth_folders[0]
                .collapsed_from_path
                .as_deref(),
            Some("alpha")
        );
        assert_eq!(
            overview.top_growth_folders[0].allocated_delta_bytes,
            122_880
        );
        assert_eq!(
            overview.top_growth_folders[0].confidence,
            DiffConfidence::Verified
        );

        // Verified shrinkage folders: beta_shrink (-163,840) & gamma_many (-163,840); locked folders isolated to coverage_changed_folders!
        assert_eq!(overview.top_shrinkage_folders.len(), 2);
        assert!(overview
            .top_shrinkage_folders
            .iter()
            .any(|f| f.relative_path == "beta_shrink" && f.allocated_delta_bytes == -163_840));
        assert!(overview
            .top_shrinkage_folders
            .iter()
            .any(|f| f.relative_path == "gamma_many" && f.allocated_delta_bytes == -163_840));

        assert_eq!(overview.coverage_changed_folders.len(), 2);
        assert!(overview.coverage_changed_folders.iter().any(|f| {
            f.relative_path == "delta_locked"
                && f.confidence == DiffConfidence::UncertainCoverageChanged
        }));
        assert!(overview.coverage_changed_folders.iter().any(|f| {
            f.relative_path == "epsilon_later_locked"
                && f.confidence == DiffConfidence::UncertainCoverageChanged
        }));

        // Inspect alpha\sub_grow -> verified Grew + verified Added, and unchanged keep.txt hidden
        let sub_grow_inspect = inspect_snapshot_diff_folder(
            &snap_1,
            &tree_1,
            &snap_2,
            &tree_2,
            &DetectiveFolderInspectorRequest {
                volume_id: vol_id.into(),
                from_snapshot_id: snap_1.snapshot_id.clone(),
                to_snapshot_id: snap_2.snapshot_id.clone(),
                relative_path: r"alpha\sub_grow".into(),
                sort_field: DetectiveDiffSortField::GrowthDesc,
                offset: 0,
                limit: 50,
            },
        )
        .expect("inspect alpha\\sub_grow");
        assert_eq!(
            sub_grow_grow_names(&sub_grow_inspect),
            vec![
                (
                    "log.bin",
                    DiffChangeKind::Grew,
                    DiffConfidence::Verified,
                    81_920
                ),
                (
                    "new_dump.dmp",
                    DiffChangeKind::Added,
                    DiffConfidence::Verified,
                    40_960
                ),
            ]
        );
        assert_eq!(sub_grow_inspect.unchanged_items_hidden, 1);

        // Inspect beta_shrink -> same-size replacement is reported as Removed + Added (NEVER guessed as Renamed!)
        let beta_inspect = inspect_snapshot_diff_folder(
            &snap_1,
            &tree_1,
            &snap_2,
            &tree_2,
            &DetectiveFolderInspectorRequest {
                volume_id: vol_id.into(),
                from_snapshot_id: snap_1.snapshot_id.clone(),
                to_snapshot_id: snap_2.snapshot_id.clone(),
                relative_path: "beta_shrink".into(),
                sort_field: DetectiveDiffSortField::NameAsc,
                offset: 0,
                limit: 50,
            },
        )
        .expect("inspect beta_shrink");
        assert_eq!(beta_inspect.items.len(), 3);
        assert!(beta_inspect.items.iter().any(|r| {
            r.name == "same_size_before.bin"
                && r.change_kind == DiffChangeKind::Removed
                && r.confidence == DiffConfidence::Verified
        }));
        assert!(beta_inspect.items.iter().any(|r| {
            r.name == "same_size_after.bin"
                && r.change_kind == DiffChangeKind::Added
                && r.confidence == DiffConfidence::Verified
        }));

        // Inspect gamma_many (>200 files) -> promoted tiny_0..tiny_4 are marked UncertainGroupedFiles, NEVER falsely Added!
        let gamma_inspect = inspect_snapshot_diff_folder(
            &snap_1,
            &tree_1,
            &snap_2,
            &tree_2,
            &DetectiveFolderInspectorRequest {
                volume_id: vol_id.into(),
                from_snapshot_id: snap_1.snapshot_id.clone(),
                to_snapshot_id: snap_2.snapshot_id.clone(),
                relative_path: "gamma_many".into(),
                sort_field: DetectiveDiffSortField::GrowthDesc,
                offset: 0,
                limit: 50,
            },
        )
        .expect("inspect gamma_many");
        assert_eq!(
            gamma_inspect.folder_confidence,
            DiffConfidence::UncertainGroupedFiles
        );
        for tiny_row in gamma_inspect
            .items
            .iter()
            .filter(|r| r.name.starts_with("tiny_"))
        {
            assert_eq!(
                tiny_row.change_kind,
                DiffChangeKind::UncertainGroupedMembership
            );
            assert_eq!(tiny_row.confidence, DiffConfidence::UncertainGroupedFiles);
        }
        assert!(gamma_inspect
            .items
            .iter()
            .any(|r| r.kind == DetectiveDiffRowKind::GroupedRemainder));
    }

    struct UnchangedWindowsNewlyUnreadableReader {
        phase: u8,
    }

    impl FsEntryReader for UnchangedWindowsNewlyUnreadableReader {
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
            let s = dir.to_string_lossy().replace('/', "\\");
            let trimmed = s.trim_end_matches('\\');

            if trimmed == "D:" {
                for name in ["projects", "vault"] {
                    if !on_entry(RawDirEntry {
                        name: OsString::from(name),
                        kind: ScannedNodeKind::Directory,
                    }) {
                        return Ok(());
                    }
                }
                return Ok(());
            }

            if trimmed.ends_with("\\projects") {
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("steady.bin"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: 81_920,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                return Ok(());
            }

            if trimmed.ends_with("\\vault") {
                if self.phase == 1 {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("locked_later.dat"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 40_960,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                    return Ok(());
                }
                return Err(DirReadError::AccessDenied("Win32 error 5".into()));
            }

            Ok(())
        }

        fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
            Ok(0)
        }
    }

    #[test]
    fn regression_unchanged_windows_usage_with_newly_unreadable_folder_shows_uncertainty_without_outside_attribution(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("gravity_p04_unreadable_reg.db")).expect("open db");
        let vol_id = "vol:{99990000-1111-2222-3333-444455556666}";

        // Identical Windows volume capacity at both scans: 0 B free delta and 0 B used delta!
        let total_win = 100_000_000u64;
        let unchanged_free = 60_000_000u64;

        let vol_d = VolumeInfo {
            volume_id: vol_id.into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("D".into()),
            mount_point: "D:\\".into(),
            label: Some("Workspace".into()),
            display_name: format_display_name(Some("Workspace"), Some("D"), DriveType::Fixed),
            file_system: Some("NTFS".into()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: compute_volume_wide_capacity(
                total_win,
                unchanged_free,
                unchanged_free,
                Some(total_win),
            ),
            caller_available_free_bytes: Some(unchanged_free),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-05T10:00:00.000Z".into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        };
        db.with_conn(|conn| volumes_repo::upsert_volumes(conn, &[vol_d]))
            .expect("seed D:");

        // Baseline Scan 1: projects (81,920 B) + vault (40,960 B) = 122,880 B readable
        let out_1 = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-unreadable-1".into(),
                volume_id: vol_id.into(),
                mount_point: PathBuf::from(r"D:\"),
                is_removable: false,
                worker_threads_override: Some(2),
            },
            Arc::new(UnchangedWindowsNewlyUnreadableReader { phase: 1 }),
            Arc::new(AtomicBool::new(false)),
            || {
                compute_volume_wide_capacity(
                    total_win,
                    unchanged_free,
                    unchanged_free,
                    Some(total_win),
                )
            },
            |_ev| {},
        );
        assert_eq!(out_1.summary.outcome, ScanOutcome::Completed);
        let tree_1 = out_1.tree_index.expect("tree 1");
        let enc_1 = tree_1.encode_compressed_binary().expect("enc 1");

        let snap_1 = db
            .with_conn(|conn| {
                scans_repo::insert_scan_summary(conn, &out_1.summary)?;
                trees_repo::upsert_encoded_latest_scan_tree(
                    conn,
                    vol_id,
                    &out_1.summary.scan_id,
                    &enc_1,
                )?;
                snapshots_repo::save_snapshot_from_scan(
                    conn,
                    vol_id,
                    &out_1.summary.scan_id,
                    Some("Baseline"),
                    true,
                    SnapshotCaptureMode::ManualBaseline,
                )
            })
            .expect("save baseline");

        // Later Scan 2: Windows free/used unchanged (0 B), but `vault` (40,960 B) becomes AccessDenied!
        let mut out_2 = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-unreadable-2".into(),
                volume_id: vol_id.into(),
                mount_point: PathBuf::from(r"D:\"),
                is_removable: false,
                worker_threads_override: Some(2),
            },
            Arc::new(UnchangedWindowsNewlyUnreadableReader { phase: 2 }),
            Arc::new(AtomicBool::new(false)),
            || {
                compute_volume_wide_capacity(
                    total_win,
                    unchanged_free,
                    unchanged_free,
                    Some(total_win),
                )
            },
            |_ev| {},
        );
        out_2.summary.finished_at = "2026-12-05T12:00:00.000Z".into();
        assert_eq!(out_2.summary.outcome, ScanOutcome::Partial);
        let tree_2 = out_2.tree_index.expect("tree 2");
        let enc_2 = tree_2.encode_compressed_binary().expect("enc 2");

        let snap_2 = db
            .with_conn(|conn| {
                scans_repo::insert_scan_summary(conn, &out_2.summary)?;
                trees_repo::upsert_encoded_latest_scan_tree(
                    conn,
                    vol_id,
                    &out_2.summary.scan_id,
                    &enc_2,
                )?;
                snapshots_repo::save_snapshot_from_scan(
                    conn,
                    vol_id,
                    &out_2.summary.scan_id,
                    None,
                    false,
                    SnapshotCaptureMode::AutoAfterBaseline,
                )
            })
            .expect("save target");

        let overview =
            compare_snapshot_trees(snap_1, &tree_1, snap_2, &tree_2).expect("compare snapshots");

        // Measured Windows change remains visible and exact (0 B) despite changed scan coverage
        assert_eq!(overview.windows_free_delta_bytes, Some(0));
        assert_eq!(overview.windows_used_delta_bytes, Some(0));

        // Scanned total dropped by 40,960 B solely because `vault` became unreadable
        assert_eq!(overview.scanned_allocated_delta_bytes, -40_960);

        // Arithmetic gap (0 - (-40,960) = +40,960 B) is reported neutrally as a measurement gap
        // with coverage uncertainty, NEVER attributed to outside-scan growth or verified shrinkage
        assert_eq!(overview.measurement_gap_bytes, Some(40_960));
        assert_eq!(
            overview.measurement_gap_relation,
            MeasurementGapRelation::WindowsHigherThanScanned
        );
        assert!(overview.has_coverage_uncertainty);
        assert_eq!(overview.coverage_summary.newly_unreadable_folders_count, 1);
        assert_eq!(
            overview.coverage_summary.newly_unreadable_baseline_bytes,
            40_960
        );
        assert_eq!(overview.coverage_summary.newly_readable_folders_count, 0);
        assert!(overview.top_growth_folders.is_empty());
        assert!(overview.top_shrinkage_folders.is_empty());
        assert_eq!(overview.coverage_changed_folders.len(), 1);
        assert_eq!(overview.coverage_changed_folders[0].relative_path, "vault");
        assert_eq!(
            overview.coverage_changed_folders[0].confidence,
            DiffConfidence::UncertainCoverageChanged
        );
    }

    #[test]
    fn posix_case_sensitive_apfs_and_linux_siblings_do_not_collapse_across_snapshot_diffs() {
        struct PosixCaseSensitiveReader {
            phase: u8,
        }
        impl FsEntryReader for PosixCaseSensitiveReader {
            fn query_cluster_bytes(&self, _mount_root: &Path) -> u64 {
                4_096
            }
            fn verify_volume_mounted(&self, _mount_root: &Path, _expected_volume_id: &str) -> bool {
                true
            }
            fn read_directory(
                &self,
                dir_path: &Path,
                on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
            ) -> Result<(), DirReadError> {
                let text = dir_path.to_string_lossy();
                if text == "/Volumes/CaseAPFS" || text == "/Volumes/CaseAPFS/" {
                    let upper_bytes = if self.phase == 1 { 4_096 } else { 20_480 };
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("Report.tar"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: upper_bytes,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from("report.tar"),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 8_192,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                }
                Ok(())
            }
            fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
                Ok(0)
            }
        }

        let out_1 = execute_volume_scan(
            ScanJobConfig {
                scan_id: "posix-snap-1".into(),
                volume_id: "macos-uuid:case-apfs".into(),
                mount_point: PathBuf::from("/Volumes/CaseAPFS"),
                is_removable: false,
                worker_threads_override: Some(1),
            },
            Arc::new(PosixCaseSensitiveReader { phase: 1 }),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(1_000_000, 900_000, 900_000, Some(1_000_000)),
            |_ev| {},
        );
        let tree_1 = out_1.tree_index.expect("tree 1");

        let out_2 = execute_volume_scan(
            ScanJobConfig {
                scan_id: "posix-snap-2".into(),
                volume_id: "macos-uuid:case-apfs".into(),
                mount_point: PathBuf::from("/Volumes/CaseAPFS"),
                is_removable: false,
                worker_threads_override: Some(1),
            },
            Arc::new(PosixCaseSensitiveReader { phase: 2 }),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(1_000_000, 883_616, 883_616, Some(1_000_000)),
            |_ev| {},
        );
        let tree_2 = out_2.tree_index.expect("tree 2");

        let snap_1 = SnapshotSummary {
            snapshot_id: "s-cs-1".into(),
            volume_id: "macos-uuid:case-apfs".into(),
            scan_id: "posix-snap-1".into(),
            mount_point_at_scan: "/Volumes/CaseAPFS".into(),
            captured_at: "2026-12-15T10:00:00Z".into(),
            saved_at: "2026-12-15T10:00:01Z".into(),
            label: Some("Before".into()),
            capture_mode: SnapshotCaptureMode::ManualBaseline,
            is_baseline: true,
            outcome: ScanOutcome::Completed,
            files_count: 2,
            folders_count: 0,
            scanned_logical_bytes: 12_288,
            scanned_allocated_bytes: 12_288,
            volume_total_bytes_at_scan: Some(1_000_000),
            volume_used_bytes_at_scan: Some(100_000),
            volume_free_bytes_at_scan: Some(900_000),
            caller_available_free_bytes_at_scan: Some(900_000),
            skipped_total_count: 0,
            skipped_access_denied_count: 0,
            skipped_reparse_count: 0,
            skipped_io_error_count: 0,
            vanished_during_scan_count: 0,
            blob_bytes: 256,
            uncompressed_bytes: 512,
        };
        let snap_2 = SnapshotSummary {
            snapshot_id: "s-cs-2".into(),
            scan_id: "posix-snap-2".into(),
            captured_at: "2026-12-15T11:00:00Z".into(),
            saved_at: "2026-12-15T11:00:01Z".into(),
            label: Some("After".into()),
            capture_mode: SnapshotCaptureMode::ManualSnapshot,
            is_baseline: false,
            scanned_logical_bytes: 28_672,
            scanned_allocated_bytes: 28_672,
            volume_used_bytes_at_scan: Some(116_384),
            volume_free_bytes_at_scan: Some(883_616),
            caller_available_free_bytes_at_scan: Some(883_616),
            ..snap_1.clone()
        };

        let overview = compare_snapshot_trees(snap_1.clone(), &tree_1, snap_2.clone(), &tree_2)
            .expect("compare posix trees");
        assert_eq!(overview.scanned_allocated_delta_bytes, 16_384);

        let root_view = inspect_snapshot_diff_folder(
            &snap_1,
            &tree_1,
            &snap_2,
            &tree_2,
            &DetectiveFolderInspectorRequest {
                volume_id: "macos-uuid:case-apfs".into(),
                from_snapshot_id: snap_1.snapshot_id.clone(),
                to_snapshot_id: snap_2.snapshot_id.clone(),
                relative_path: String::new(),
                sort_field: DetectiveDiffSortField::GrowthDesc,
                offset: 0,
                limit: 50,
            },
        )
        .expect("inspect root");
        let rows = sub_grow_grow_names(&root_view);
        assert!(
            rows.contains(&(
                "Report.tar",
                DiffChangeKind::Grew,
                DiffConfidence::Verified,
                16_384
            )),
            "uppercase Report.tar must report exact +16384 B growth"
        );
        assert!(
            !rows
                .iter()
                .any(|(n, _, _, d)| *n == "report.tar" && *d != 0),
            "lowercase report.tar must remain untouched without collapsing into Report.tar"
        );
    }

    fn sub_grow_grow_names(
        resp: &DetectiveFolderInspectorResponse,
    ) -> Vec<(&str, DiffChangeKind, DiffConfidence, i64)> {
        resp.items
            .iter()
            .map(|r| {
                (
                    r.name.as_str(),
                    r.change_kind,
                    r.confidence,
                    r.allocated_delta_bytes,
                )
            })
            .collect()
    }
}
