use std::collections::HashSet;
use std::sync::Arc;

use core::packing::aggregates::file_entry::FileEntry;
use core::packing::aggregates::project::{Project, compare_paths_folders_first};
use core::shared_kernel::fs::file_kind::{FileKind, contains_ignore_ascii_case};

use crate::theme::format_project_path_smart;

use super::{FlatTreeNode, TreeNodeKind, TreeSortMode, TriState};

pub const TOP_HEAVY_FILES_LIMIT: usize = 20;
pub(super) const HEATMAP_WARN_BYTES: u64 = 15 * 1024;
pub(super) const HEATMAP_HEAVY_BYTES: u64 = 50 * 1024;

#[derive(Debug, Clone, Default)]
pub struct FlatTreeProjection {
    visible_nodes: Arc<[FlatTreeNode]>,
    auto_dep_depths: Arc<[Option<u8>]>,
    total_indexed_files: usize,
    selected_files: usize,
}

impl FlatTreeProjection {
    #[inline]
    pub fn build(project: &Project, collapsed_dirs: &HashSet<String>, search_query: &str) -> Self {
        Self::build_with_mode(project, collapsed_dirs, search_query, TreeSortMode::AlphabeticalTree)
    }

    pub fn build_with_mode(
        project: &Project,
        collapsed_dirs: &HashSet<String>,
        search_query: &str,
        sort_mode: TreeSortMode,
    ) -> Self {
        let empty_extra = HashSet::new();
        Self::build_with_mode_and_dirs(
            project,
            collapsed_dirs,
            search_query,
            sort_mode,
            &empty_extra,
        )
    }

    pub fn build_with_mode_and_dirs(
        project: &Project,
        collapsed_dirs: &HashSet<String>,
        search_query: &str,
        sort_mode: TreeSortMode,
        extra_dirs: &HashSet<String>,
    ) -> Self {
        if sort_mode == TreeSortMode::TopHeavyFiles {
            return Self::build_top_heavy_files(project, search_query);
        }
        let mut proj = Self::build_hierarchical(project, collapsed_dirs, search_query);
        if !extra_dirs.is_empty() {
            proj.inject_empty_directories(extra_dirs, collapsed_dirs, search_query);
        }
        proj
    }

    fn inject_empty_directories(
        &mut self,
        extra_dirs: &HashSet<String>,
        collapsed_dirs: &HashSet<String>,
        search_query: &str,
    ) {
        let clean_query = search_query.trim();
        let has_query = !clean_query.is_empty();
        let mut nodes_vec = self.visible_nodes.to_vec();
        let mut sorted_extra: Vec<&String> = extra_dirs.iter().collect();
        sorted_extra.sort_unstable_by(|a, b| compare_paths_folders_first(a, b));

        for dir_path in sorted_extra {
            if has_query && !contains_ignore_ascii_case(dir_path, clean_query) {
                continue;
            }
            if !has_query && is_parent_collapsed(dir_path, collapsed_dirs) {
                continue;
            }
            if nodes_vec.iter().any(|n| n.is_dir() && &n.path == dir_path) {
                continue;
            }
            let (display_name, depth) = extract_name_and_depth(dir_path);
            let new_node = FlatTreeNode {
                path: dir_path.clone(),
                display_name: display_name.to_owned(),
                depth,
                kind: TreeNodeKind::Directory { file_count: 0, selected_count: 0, size_bytes: 0 },
                is_expanded: !collapsed_dirs.contains(dir_path),
                check_state: TriState::Unchecked,
            };
            let insert_pos = nodes_vec
                .iter()
                .position(|n| compare_paths_folders_first(&n.path, dir_path).is_gt())
                .unwrap_or(nodes_vec.len());
            nodes_vec.insert(insert_pos, new_node);
        }
        self.visible_nodes = Arc::from(nodes_vec);
    }

    fn build_top_heavy_files(project: &Project, search_query: &str) -> Self {
        let entries = project.entries();
        let clean_query = search_query.trim();
        let has_query = !clean_query.is_empty();

        let mut candidates: Vec<&FileEntry> = entries
            .iter()
            .filter(|e| {
                let is_allowed_secret = e.kind == FileKind::Secret
                    && project.preset().is_secret_explicitly_allowed(&e.rel_path);
                e.can_select(is_allowed_secret)
                    && (!has_query || contains_ignore_ascii_case(&e.rel_path, clean_query))
            })
            .collect();

        candidates.sort_unstable_by(|a, b| {
            b.size_bytes.cmp(&a.size_bytes).then_with(|| a.rel_path.cmp(&b.rel_path))
        });
        candidates.truncate(TOP_HEAVY_FILES_LIMIT);

        let has_auto_deps = project.auto_dependency_count() > 0;
        let mut nodes = Vec::with_capacity(candidates.len());
        let mut auto_dep_depths =
            Vec::with_capacity(if has_auto_deps { candidates.len() } else { 0 });
        for entry in candidates {
            let is_secret_unlocked = entry.kind == FileKind::Secret
                && project.preset().is_secret_explicitly_allowed(&entry.rel_path);
            if has_auto_deps {
                auto_dep_depths
                    .push(project.selection_origin_for_path(&entry.rel_path).auto_depth());
            }
            nodes.push(FlatTreeNode {
                path: entry.rel_path.clone(),
                display_name: format_project_path_smart(&entry.rel_path, 38),
                depth: 0,
                kind: TreeNodeKind::File {
                    kind: entry.kind,
                    size_bytes: entry.size_bytes,
                    lock_reason: entry.lock_reason.clone(),
                    is_secret_unlocked,
                },
                is_expanded: false,
                check_state: if entry.is_selected {
                    TriState::Checked
                } else {
                    TriState::Unchecked
                },
            });
        }

        let selectable_total = count_selectable_entries(project);
        Self {
            visible_nodes: Arc::from(nodes),
            auto_dep_depths: Arc::from(auto_dep_depths),
            total_indexed_files: selectable_total,
            selected_files: project.selected_files_count(),
        }
    }

    fn build_hierarchical(
        project: &Project,
        collapsed_dirs: &HashSet<String>,
        search_query: &str,
    ) -> Self {
        let entries = project.entries();
        let preset = project.preset();
        let clean_query = search_query.trim();
        let has_query = !clean_query.is_empty();
        let has_transit_rules = !preset.folder_filters.only_folders.is_empty()
            || !preset.folder_filters.folder_overrides.is_empty();
        let has_allowed_secrets = !preset.explicitly_allowed_secrets.is_empty();
        let initial_cap = if has_query {
            (entries.len() / 32).clamp(64, 2048)
        } else if !collapsed_dirs.is_empty() {
            (entries.len() / 8).clamp(128, 8192)
        } else {
            entries.len() + (entries.len() / 8) + 8
        };
        let mut nodes = Vec::with_capacity(initial_cap);
        let mut active_dir_stack: Vec<&str> = Vec::with_capacity(16);
        let mut dir_prefixes_buf: Vec<&str> = Vec::with_capacity(16);
        let mut last_emitted_parent: Option<&str> = None;
        let mut last_emitted_depth = 0_u8;
        let can_count_single_pass = !has_query && collapsed_dirs.is_empty();
        let mut single_pass_selectable = 0_usize;
        let mut idx = 0;
        while idx < entries.len() {
            let Some(entry) = entries.get(idx) else {
                break;
            };
            if can_count_single_pass {
                let is_allowed_secret =
                    has_allowed_secrets && preset.is_secret_explicitly_allowed(&entry.rel_path);
                if entry.can_select(is_allowed_secret) {
                    single_pass_selectable += 1;
                }
            }
            if has_query && !contains_ignore_ascii_case(&entry.rel_path, clean_query) {
                idx += 1;
                continue;
            }
            let (parent_dir, file_name) = match entry.rel_path.rfind('/') {
                Some(pos) => (
                    entry.rel_path.get(..pos).unwrap_or(""),
                    entry.rel_path.get(pos + 1..).unwrap_or(&entry.rel_path),
                ),
                None => ("", entry.rel_path.as_str()),
            };
            let depth = if last_emitted_parent == Some(parent_dir) {
                last_emitted_depth
            } else {
                let skipped_children = emit_parent_directories_for_entry(
                    idx,
                    project,
                    collapsed_dirs,
                    has_query,
                    has_transit_rules,
                    &mut active_dir_stack,
                    &mut dir_prefixes_buf,
                    &mut nodes,
                );
                if !has_query && skipped_children > 0 {
                    last_emitted_parent = None;
                    idx += skipped_children;
                    continue;
                }
                if !has_query && is_under_collapsed_dir(&entry.rel_path, collapsed_dirs) {
                    last_emitted_parent = None;
                    idx += 1;
                    continue;
                }
                let raw_depth = u8::try_from(dir_prefixes_buf.len()).unwrap_or(u8::MAX);
                let skipped_transit = if has_transit_rules {
                    active_dir_stack
                        .iter()
                        .filter(|anc| preset.is_excluded_transit_folder(anc))
                        .count()
                } else {
                    0
                };
                let computed_depth =
                    raw_depth.saturating_sub(u8::try_from(skipped_transit).unwrap_or(0));
                last_emitted_parent = Some(parent_dir);
                last_emitted_depth = computed_depth;
                computed_depth
            };
            let is_secret_unlocked = has_allowed_secrets
                && entry.kind == FileKind::Secret
                && preset.is_secret_explicitly_allowed(&entry.rel_path);
            nodes.push(build_file_leaf_node(entry, file_name, depth, is_secret_unlocked));
            idx += 1;
        }
        let auto_dep_depths = collect_auto_dep_depths(project, &nodes);
        let selectable_total = if can_count_single_pass {
            single_pass_selectable
        } else {
            count_selectable_entries(project)
        };
        Self {
            visible_nodes: Arc::from(nodes),
            auto_dep_depths: Arc::from(auto_dep_depths),
            total_indexed_files: selectable_total,
            selected_files: project.selected_files_count(),
        }
    }

    #[inline]
    pub fn visible_nodes(&self) -> &[FlatTreeNode] {
        &self.visible_nodes
    }

    #[inline]
    pub fn visible_nodes_arc(&self) -> Arc<[FlatTreeNode]> {
        Arc::clone(&self.visible_nodes)
    }

    #[inline]
    pub fn auto_dep_depths_arc(&self) -> Arc<[Option<u8>]> {
        Arc::clone(&self.auto_dep_depths)
    }

    #[inline]
    pub const fn total_indexed_files(&self) -> usize {
        self.total_indexed_files
    }

    #[inline]
    pub const fn selected_files(&self) -> usize {
        self.selected_files
    }

    #[inline]
    pub const fn master_check_state(&self) -> TriState {
        if self.selected_files == 0 || self.total_indexed_files == 0 {
            TriState::Unchecked
        } else if self.selected_files >= self.total_indexed_files {
            TriState::Checked
        } else {
            TriState::Indeterminate
        }
    }
}

#[inline]
fn build_file_leaf_node(
    entry: &FileEntry,
    display_name: &str,
    depth: u8,
    is_secret_unlocked: bool,
) -> FlatTreeNode {
    FlatTreeNode {
        path: entry.rel_path.clone(),
        display_name: display_name.to_owned(),
        depth,
        kind: TreeNodeKind::File {
            kind: entry.kind,
            size_bytes: entry.size_bytes,
            lock_reason: entry.lock_reason.clone(),
            is_secret_unlocked,
        },
        is_expanded: false,
        check_state: if entry.is_selected { TriState::Checked } else { TriState::Unchecked },
    }
}

fn collect_auto_dep_depths(project: &Project, nodes: &[FlatTreeNode]) -> Vec<Option<u8>> {
    if project.auto_dependency_count() == 0 {
        return Vec::new();
    }
    nodes
        .iter()
        .map(|n| {
            if n.is_dir() { None } else { project.selection_origin_for_path(&n.path).auto_depth() }
        })
        .collect()
}

fn count_selectable_entries(project: &Project) -> usize {
    let has_allowed_secrets = !project.preset().explicitly_allowed_secrets.is_empty();
    project
        .entries()
        .iter()
        .filter(|e| {
            let is_allowed_secret =
                has_allowed_secrets && project.preset().is_secret_explicitly_allowed(&e.rel_path);
            e.can_select(is_allowed_secret)
        })
        .count()
}

#[allow(clippy::too_many_arguments)]
fn emit_parent_directories_for_entry<'a>(
    entry_idx: usize,
    project: &'a Project,
    collapsed_dirs: &HashSet<String>,
    ignore_collapsed: bool,
    has_transit_rules: bool,
    active_dir_stack: &mut Vec<&'a str>,
    dir_prefixes: &mut Vec<&'a str>,
    out_nodes: &mut Vec<FlatTreeNode>,
) -> usize {
    let entries = project.entries();
    let Some(entry) = entries.get(entry_idx) else {
        return 0;
    };
    let rel_path = entry.rel_path.as_str();
    dir_prefixes.clear();
    for (byte_pos, b) in rel_path.bytes().enumerate() {
        if b == b'/'
            && byte_pos > 0
            && let Some(prefix) = rel_path.get(..byte_pos)
        {
            dir_prefixes.push(prefix);
        }
    }
    let common_len =
        active_dir_stack.iter().zip(dir_prefixes.iter()).take_while(|(a, b)| **a == **b).count();
    active_dir_stack.truncate(common_len);
    let preset = project.preset();
    let mut skipped_transit_ancestors = if has_transit_rules {
        active_dir_stack.iter().filter(|anc| preset.is_excluded_transit_folder(anc)).count()
    } else {
        0
    };
    for &dir_prefix in dir_prefixes.get(common_len..).unwrap_or(&[]) {
        active_dir_stack.push(dir_prefix);
        if has_transit_rules && preset.is_excluded_transit_folder(dir_prefix) {
            skipped_transit_ancestors += 1;
            continue;
        }
        if !ignore_collapsed && is_parent_collapsed(dir_prefix, collapsed_dirs) {
            continue;
        }
        let (raw_dir_name, raw_depth) = extract_name_and_depth(dir_prefix);
        let effective_depth =
            raw_depth.saturating_sub(u8::try_from(skipped_transit_ancestors).unwrap_or(0));
        let display_name = if skipped_transit_ancestors > 0 && effective_depth == 0 {
            dir_prefix.to_owned()
        } else {
            raw_dir_name.to_owned()
        };
        let (file_count, selected_count, size_bytes, check_state) =
            compute_directory_stats(entries, entry_idx, dir_prefix, project);
        let is_expanded = ignore_collapsed || !collapsed_dirs.contains(dir_prefix);

        out_nodes.push(FlatTreeNode {
            path: dir_prefix.to_owned(),
            display_name,
            depth: effective_depth,
            kind: TreeNodeKind::Directory { file_count, selected_count, size_bytes },
            is_expanded,
            check_state,
        });

        if !is_expanded && file_count > 0 {
            return file_count;
        }
    }
    0
}

fn compute_directory_stats(
    entries: &[FileEntry],
    start_idx: usize,
    dir_prefix: &str,
    project: &Project,
) -> (usize, usize, u64, TriState) {
    let mut total_files = 0_usize;
    let mut selectable_files = 0_usize;
    let mut selected_files = 0_usize;
    let mut total_bytes = 0_u64;
    let tail = entries.get(start_idx..).unwrap_or(&[]);
    let has_allowed_secrets = !project.preset().explicitly_allowed_secrets.is_empty();

    for entry in tail {
        if !is_inside_directory(&entry.rel_path, dir_prefix) {
            break;
        }
        total_files += 1;
        total_bytes = total_bytes.saturating_add(entry.size_bytes);
        let is_allowed_secret =
            has_allowed_secrets && project.preset().is_secret_explicitly_allowed(&entry.rel_path);
        if entry.can_select(is_allowed_secret) {
            selectable_files += 1;
            if entry.is_selected {
                selected_files += 1;
            }
        }
    }

    let check_state = if selected_files == 0 {
        TriState::Unchecked
    } else if selectable_files > 0 && selected_files == selectable_files {
        TriState::Checked
    } else {
        TriState::Indeterminate
    };

    (total_files, selected_files, total_bytes, check_state)
}

#[inline]
fn is_inside_directory(rel_path: &str, dir_prefix: &str) -> bool {
    rel_path.starts_with(dir_prefix)
        && rel_path.as_bytes().get(dir_prefix.len()).copied() == Some(b'/')
}

#[inline]
fn is_parent_collapsed(path: &str, collapsed_dirs: &HashSet<String>) -> bool {
    if collapsed_dirs.is_empty() {
        return false;
    }
    for (pos, ch) in path.char_indices() {
        if ch == '/'
            && let Some(parent) = path.get(..pos)
            && collapsed_dirs.contains(parent)
        {
            return true;
        }
    }
    false
}

#[inline]
fn is_under_collapsed_dir(file_path: &str, collapsed_dirs: &HashSet<String>) -> bool {
    is_parent_collapsed(file_path, collapsed_dirs)
}

#[inline]
fn extract_name_and_depth(path: &str) -> (&str, u8) {
    let mut slashes = 0_u8;
    let mut last_slash = None;
    for (idx, b) in path.bytes().enumerate() {
        if b == b'/' {
            slashes = slashes.saturating_add(1);
            last_slash = Some(idx);
        }
    }
    let name = match last_slash {
        Some(pos) => path.get(pos + 1..).unwrap_or(path),
        None => path,
    };
    (name, slashes)
}
