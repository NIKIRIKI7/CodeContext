use std::collections::HashSet;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use core::packing::aggregates::file_entry::FileEntry;
use core::packing::aggregates::project::{Project, compare_paths_folders_first};
use core::shared_kernel::fs::file_kind::{FileKind, contains_ignore_ascii_case};
use gpui::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    div, px, uniform_list,
};

use crate::locale::UiLabels;
use crate::shared::primitives::badge::{Badge, BadgeVariant};
use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_icon, render_vector_checkbox};
use crate::theme::{
    ColorTokens, ThemeTokens, active_theme, format_bytes_human, format_project_path_smart,
};

pub const TOP_HEAVY_FILES_LIMIT: usize = 20;
pub const MAX_VISIBLE_FILTER_CHIPS: usize = 5;
const HEATMAP_WARN_BYTES: u64 = 15 * 1024;
const HEATMAP_HEAVY_BYTES: u64 = 50 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickFilterChipKind {
    Extension(String),
    ExcludedFolder(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickFilterChip {
    pub label: String,
    pub active: bool,
    pub kind: QuickFilterChipKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateEntryKind {
    File,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatingEntryState {
    pub parent_dir: String,
    pub kind: CreateEntryKind,
    pub draft_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeContextMenuState {
    pub target_path: String,
    pub is_dir: bool,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreeSortMode {
    #[default]
    AlphabeticalTree,
    TopHeavyFiles,
}

impl TreeSortMode {
    #[must_use]
    #[inline]
    pub const fn toggle(self) -> Self {
        match self {
            Self::AlphabeticalTree => Self::TopHeavyFiles,
            Self::TopHeavyFiles => Self::AlphabeticalTree,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriState {
    Checked,
    Unchecked,
    Indeterminate,
}

impl TriState {
    #[inline]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Checked => "[✓]",
            Self::Unchecked => "[ ]",
            Self::Indeterminate => "[-]",
        }
    }

    #[inline]
    pub const fn next_target_selection(self) -> bool {
        !matches!(self, Self::Checked)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeNodeKind {
    Directory { file_count: usize, selected_count: usize, size_bytes: u64 },
    File { kind: FileKind, size_bytes: u64, lock_reason: Option<String>, is_secret_unlocked: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatTreeNode {
    pub path: String,
    pub display_name: String,
    pub depth: u8,
    pub kind: TreeNodeKind,
    pub is_expanded: bool,
    pub check_state: TriState,
}

impl FlatTreeNode {
    #[inline]
    pub const fn is_dir(&self) -> bool {
        matches!(self.kind, TreeNodeKind::Directory { .. })
    }
}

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

pub type TreeNodeActionHandler = Arc<dyn Fn(&str, bool, &mut Window, &mut App) + 'static>;
pub type TreePathHandler = Arc<dyn Fn(&str, &mut Window, &mut App) + 'static>;
pub type TreeBulkActionHandler = Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
pub type TreeFileSelectHandler = Arc<dyn Fn(usize, &str, &mut Window, &mut App) + 'static>;
pub type TreeContextMenuHandler =
    Arc<dyn Fn(&str, bool, f32, f32, &mut Window, &mut App) + 'static>;

#[derive(Clone, Default)]
struct TreeCallbacks {
    toggle_check: Option<TreeNodeActionHandler>,
    toggle_expand: Option<TreePathHandler>,
    click_folder_label: Option<TreePathHandler>,
    select_file: Option<TreeFileSelectHandler>,
    toggle_secret_unlock: Option<TreePathHandler>,
    open_context_menu: Option<TreeContextMenuHandler>,
    close_context_menu: Option<TreeBulkActionHandler>,
    start_create_file: Option<TreePathHandler>,
    start_create_folder: Option<TreePathHandler>,
    start_rename_path: Option<TreePathHandler>,
    delete_path: Option<TreePathHandler>,
    submit_rename: Option<TreeBulkActionHandler>,
    cancel_rename: Option<TreeBulkActionHandler>,
    master_toggle_all: Option<TreeBulkActionHandler>,
    toggle_expand_collapse_all: Option<TreeBulkActionHandler>,
    toggle_sort_mode: Option<TreeBulkActionHandler>,
    toggle_regex_mode: Option<TreeBulkActionHandler>,
    focus_search: Option<TreeBulkActionHandler>,
    clear_search: Option<TreeBulkActionHandler>,
    open_project: Option<TreeBulkActionHandler>,
}

#[derive(IntoElement)]
pub struct FileTreeComponent {
    projection: FlatTreeProjection,
    focused_index: Option<usize>,
    context_menu: Option<TreeContextMenuState>,
    creating_entry: Option<CreatingEntryState>,
    renaming_target_and_draft: Option<(String, String)>,
    show_file_sizes: bool,
    show_size_heatmap: bool,
    sort_mode: TreeSortMode,
    search_query: String,
    search_focused: bool,
    regex_mode_open: bool,
    active_filters_count: usize,
    all_collapsed: bool,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    scroll_handle: Option<UniformListScrollHandle>,
    callbacks: TreeCallbacks,
}

impl fmt::Debug for FileTreeComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileTreeComponent")
            .field("projection", &self.projection)
            .field("search_query", &self.search_query)
            .finish_non_exhaustive()
    }
}

impl FileTreeComponent {
    #[inline]
    pub fn new(projection: FlatTreeProjection, labels: &'static UiLabels) -> Self {
        Self {
            projection,
            focused_index: None,
            context_menu: None,
            creating_entry: None,
            renaming_target_and_draft: None,
            show_file_sizes: true,
            show_size_heatmap: true,
            sort_mode: TreeSortMode::AlphabeticalTree,
            search_query: String::new(),
            search_focused: false,
            regex_mode_open: false,
            active_filters_count: 0,
            all_collapsed: false,
            labels,
            theme: active_theme(),
            scroll_handle: None,
            callbacks: TreeCallbacks::default(),
        }
    }

    #[must_use]
    #[inline]
    pub const fn with_size_display(mut self, show_sizes: bool, show_heatmap: bool) -> Self {
        self.show_file_sizes = show_sizes;
        self.show_size_heatmap = show_heatmap;
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_sort_mode(mut self, sort_mode: TreeSortMode) -> Self {
        self.sort_mode = sort_mode;
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_sort_mode(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_sort_mode = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_theme(mut self, theme: &'static ThemeTokens) -> Self {
        self.theme = theme;
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_focused_index(mut self, focused_index: Option<usize>) -> Self {
        self.focused_index = focused_index;
        self
    }

    #[must_use]
    #[inline]
    pub fn with_rename_state(mut self, target_and_draft: Option<(String, String)>) -> Self {
        self.renaming_target_and_draft = target_and_draft;
        self
    }

    #[must_use]
    #[inline]
    pub fn with_creating_state(mut self, creating: Option<CreatingEntryState>) -> Self {
        self.creating_entry = creating;
        self
    }

    #[must_use]
    #[inline]
    pub fn with_context_menu(mut self, menu: Option<TreeContextMenuState>) -> Self {
        self.context_menu = menu;
        self
    }

    #[must_use]
    pub fn on_context_menu(
        mut self,
        on_open: impl Fn(&str, bool, f32, f32, &mut Window, &mut App) + 'static,
        on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_click_folder_label: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.open_context_menu = Some(Arc::new(on_open));
        self.callbacks.close_context_menu = Some(Arc::new(on_close));
        self.callbacks.click_folder_label = Some(Arc::new(on_click_folder_label));
        self
    }

    #[must_use]
    pub fn on_create_operations(
        mut self,
        on_new_file: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_new_folder: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.start_create_file = Some(Arc::new(on_new_file));
        self.callbacks.start_create_folder = Some(Arc::new(on_new_folder));
        self
    }

    #[must_use]
    pub fn on_fs_operations(
        mut self,
        on_start_rename: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_delete_path: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_submit_rename: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_cancel_rename: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.start_rename_path = Some(Arc::new(on_start_rename));
        self.callbacks.delete_path = Some(Arc::new(on_delete_path));
        self.callbacks.submit_rename = Some(Arc::new(on_submit_rename));
        self.callbacks.cancel_rename = Some(Arc::new(on_cancel_rename));
        self
    }

    #[must_use]
    #[inline]
    pub fn with_search_state(mut self, query: String, focused: bool, all_collapsed: bool) -> Self {
        self.search_query = query;
        self.search_focused = focused;
        self.all_collapsed = all_collapsed;
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_filter_modal_indicator(
        mut self,
        modal_open: bool,
        active_filters_count: usize,
    ) -> Self {
        self.regex_mode_open = modal_open;
        self.active_filters_count = active_filters_count;
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_regex_mode(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_regex_mode = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn track_scroll(mut self, handle: UniformListScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_check(
        mut self,
        handler: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_check = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_expand(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_expand = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_select_file(
        mut self,
        handler: impl Fn(usize, &str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.select_file = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_secret_unlock(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_secret_unlock = Some(Arc::new(handler));
        self
    }

    #[must_use]
    pub fn with_compact_header_actions(
        mut self,
        on_master_toggle_all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_toggle_expand_collapse: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_focus_search: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_clear_search: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.master_toggle_all = Some(Arc::new(on_master_toggle_all));
        self.callbacks.toggle_expand_collapse_all = Some(Arc::new(on_toggle_expand_collapse));
        self.callbacks.focus_search = Some(Arc::new(on_focus_search));
        self.callbacks.clear_search = Some(Arc::new(on_clear_search));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_open_project(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.open_project = Some(Arc::new(handler));
        self
    }

    fn render_compact_tree_toolbar(&self) -> impl IntoElement + use<> {
        let theme = self.theme;
        let labels = self.labels;
        let colors = &theme.colors;
        let master_state = self.projection.master_check_state();
        let (check_background, check_border, check_foreground) = match master_state {
            TriState::Checked => (colors.badge_accent.bg, colors.cyan, colors.cyan),
            TriState::Indeterminate => (colors.badge_warning.bg, colors.warning, colors.warning),
            TriState::Unchecked => (colors.bg_elevated, colors.border_active, colors.text_muted),
        };

        let mut master_check = render_vector_checkbox(
            master_state == TriState::Checked,
            master_state == TriState::Indeterminate,
            16.0,
            check_background,
            check_border,
            check_foreground,
            theme.radius.sm,
        )
        .id("tree-master-checkbox")
        .cursor_pointer();

        if let Some(ref cb) = self.callbacks.master_toggle_all {
            let cb_clone = Arc::clone(cb);
            master_check = master_check.on_click(move |ev, w, c| cb_clone(ev, w, c));
        }

        let search_box = render_search_box(
            &self.search_query,
            self.search_focused,
            self.regex_mode_open,
            self.active_filters_count,
            labels,
            theme,
            &self.callbacks,
        );

        let is_heavy = self.sort_mode == TreeSortMode::TopHeavyFiles;
        let sort_text = if is_heavy {
            format!("{} ▾", labels.tree_sort_heavy)
        } else {
            format!("{} ▾", labels.tree_sort_az)
        };
        let mut sort_btn = UiButton::new("tree-sort-mode-btn", sort_text)
            .variant(ButtonVariant::Ghost)
            .with_theme(theme)
            .active(is_heavy);
        if let Some(ref cb) = self.callbacks.toggle_sort_mode {
            let cb_clone = Arc::clone(cb);
            sort_btn = sort_btn.on_click(move |ev, w, c| {
                c.stop_propagation();
                cb_clone(ev, w, c);
            });
        }

        let fold_icon =
            if self.all_collapsed { UiIcon::ChevronsUpDown } else { UiIcon::ChevronsDownUp };
        let mut fold_btn = UiButton::icon_only("tree-fold-all-btn", fold_icon)
            .variant(ButtonVariant::Ghost)
            .with_theme(theme)
            .active(self.all_collapsed);
        if let Some(ref cb) = self.callbacks.toggle_expand_collapse_all {
            let cb_clone = Arc::clone(cb);
            fold_btn = fold_btn.on_click(move |ev, w, c| {
                c.stop_propagation();
                cb_clone(ev, w, c);
            });
        }

        div()
            .w_full()
            .h(px(theme.layout.pane_header_height))
            .px(px(theme.spacing.lg))
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.bg_panel)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.spacing.xs))
            .child(master_check)
            .child(search_box)
            .child(sort_btn)
            .child(fold_btn)
    }
}

impl RenderOnce for FileTreeComponent {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let labels = self.labels;
        let nodes = self.projection.visible_nodes_arc();
        let item_count = nodes.len();

        let header = self.render_compact_tree_toolbar();
        let creating_row_opt =
            self.creating_entry.as_ref().map(|c| render_inline_creating_row(c, theme));

        if item_count == 0 && creating_row_opt.is_none() {
            let mut open_btn =
                UiButton::new("btn-empty-tree-open-project", labels.btn_open_folder_prompt)
                    .icon(UiIcon::FolderOpen)
                    .variant(ButtonVariant::Primary)
                    .with_theme(theme);
            if let Some(ref cb) = self.callbacks.open_project {
                let cb_clone = Arc::clone(cb);
                open_btn = open_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
            }

            return div()
                .size_full()
                .flex()
                .flex_col()
                .bg(theme.colors.bg_panel)
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(theme.spacing.md))
                        .p(px(theme.spacing.xxl))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.colors.text_secondary)
                                .child(labels.empty_project_hint),
                        )
                        .child(open_btn),
                )
                .into_any_element();
        }

        let ctx_menu_overlay = self
            .context_menu
            .as_ref()
            .map(|m| render_tree_context_menu_overlay(m, labels, theme, &self.callbacks));
        let root_ctx_cb = self.callbacks.open_context_menu.clone();
        let auto_dep_depths = self.projection.auto_dep_depths_arc();
        let callbacks = self.callbacks;
        let focused_index = self.focused_index;
        let renaming_state = self.renaming_target_and_draft;
        let show_sizes = self.show_file_sizes;
        let show_heatmap = self.show_size_heatmap;
        let list = uniform_list(
            "context-packer-file-tree",
            item_count,
            move |range: Range<usize>, _window: &mut Window, _cx: &mut App| {
                let mut rows = Vec::with_capacity(range.len());
                for row_idx in range {
                    if let Some(node) = nodes.get(row_idx) {
                        let is_focused = focused_index == Some(row_idx);
                        let row_rename_draft = renaming_state
                            .as_ref()
                            .filter(|(target, _)| target == &node.path)
                            .map(|(_, draft)| draft.as_str());
                        let dep_depth = auto_dep_depths.get(row_idx).copied().flatten();
                        rows.push(render_tree_row(
                            row_idx,
                            node,
                            is_focused,
                            row_rename_draft,
                            (show_sizes, show_heatmap),
                            dep_depth,
                            labels,
                            theme,
                            &callbacks,
                        ));
                    }
                }
                rows
            },
        )
        .size_full();

        let tracked =
            if let Some(handle) = self.scroll_handle { list.track_scroll(handle) } else { list };

        let mut tree_body = div().flex_1().overflow_hidden().child(tracked);
        if let Some(cb) = root_ctx_cb {
            tree_body = tree_body.on_mouse_down(
                gpui::MouseButton::Right,
                move |ev: &gpui::MouseDownEvent, win, cx| {
                    let x = ev.position.x / px(1.0);
                    let y = ev.position.y / px(1.0);
                    cb("", true, x, y, win, cx);
                },
            );
        }

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.bg_panel)
            .overflow_hidden()
            .child(header)
            .children(creating_row_opt)
            .child(tree_body)
            .children(ctx_menu_overlay)
            .into_any_element()
    }
}

fn render_search_box(
    search_query: &str,
    search_focused: bool,
    regex_mode_open: bool,
    active_filters_count: usize,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let has_query = !search_query.is_empty();
    let placeholder = labels.tree_filter_placeholder;
    let search_display = if search_focused && has_query {
        SharedString::from(format!("{search_query}▏"))
    } else if has_query {
        SharedString::from(search_query.to_owned())
    } else if search_focused {
        SharedString::from(format!("▏{placeholder}"))
    } else {
        SharedString::from(placeholder)
    };

    let mut right_controls = div().flex().flex_row().items_center().gap(px(theme.spacing.xs));

    if has_query || search_focused {
        let mut clear_btn = div()
            .id("tree-search-clear-btn")
            .p(px(2.0))
            .rounded(px(theme.radius.sm))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .child(render_icon(UiIcon::X, 12.0, colors.text_secondary));
        if let Some(ref cb) = callbacks.clear_search {
            let cb_clone = Arc::clone(cb);
            clear_btn = clear_btn.on_click(move |ev, w, c| {
                c.stop_propagation();
                cb_clone(ev, w, c);
            });
        }
        right_controls = right_controls.child(clear_btn);
    }

    let is_regex_active = regex_mode_open || active_filters_count > 0;
    let hover_bg = colors.bg_hover;
    let regex_label = if active_filters_count > 0 {
        SharedString::from(format!(".* {active_filters_count}"))
    } else {
        SharedString::from(".*")
    };

    let mut regex_btn = div()
        .id("tree-search-regex-btn")
        .h(px(20.0))
        .px(px(4.0))
        .rounded(px(theme.radius.sm))
        .border_1()
        .border_color(if is_regex_active { colors.cyan } else { colors.border })
        .bg(if is_regex_active { colors.badge_accent.bg } else { colors.bg_panel })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .font_family(crate::theme::FONT_FAMILY_MONO)
        .text_xs()
        .text_color(if is_regex_active { colors.cyan } else { colors.text_muted })
        .child(regex_label);

    if let Some(ref cb) = callbacks.toggle_regex_mode {
        let cb_clone = Arc::clone(cb);
        regex_btn = regex_btn.on_click(move |ev, w, c| {
            c.stop_propagation();
            cb_clone(ev, w, c);
        });
    }
    right_controls = right_controls.child(regex_btn);

    let mut search_box = div()
        .id("tree-interactive-search-box")
        .flex_1()
        .min_w(px(0.0))
        .h(px(theme.layout.control_height))
        .px(px(theme.spacing.md))
        .rounded(px(theme.radius.md))
        .border_1()
        .border_color(if search_focused { colors.cyan } else { colors.border })
        .bg(colors.bg_elevated)
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.xs))
        .child(render_icon(
            UiIcon::Search,
            13.0,
            if search_focused { colors.cyan } else { colors.text_muted },
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(if has_query || search_focused {
                    colors.text_primary
                } else {
                    colors.text_muted
                })
                .child(search_display),
        )
        .child(right_controls);

    if let Some(ref cb) = callbacks.focus_search {
        let cb_clone = Arc::clone(cb);
        search_box = search_box.on_click(move |ev, w, c| {
            c.stop_propagation();
            cb_clone(ev, w, c);
        });
    }

    search_box
}

#[allow(clippy::too_many_arguments)]
fn render_tree_row(
    row_idx: usize,
    node: &FlatTreeNode,
    is_focused: bool,
    rename_draft: Option<&str>,
    size_opts: (bool, bool),
    auto_dep_depth: Option<u8>,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let (show_sizes, show_heatmap) = size_opts;
    let indent_px =
        f32::from(node.depth) * theme.layout.tree_indent_step + theme.layout.tree_indent_base;
    let (chevron_el, check_el, name_el) =
        build_tree_row_interactive_cells(row_idx, node, is_focused, rename_draft, theme, callbacks);
    let (leading_icon, count_chip, size_label, secret_unlock_btn) = render_node_metadata(
        row_idx,
        node,
        auto_dep_depth,
        labels,
        theme,
        callbacks.toggle_secret_unlock.clone(),
    );
    let hover_bg = colors.bg_hover;
    let row_bg =
        if is_focused || rename_draft.is_some() { colors.bg_elevated } else { colors.bg_panel };

    let size_color =
        if show_heatmap { node_size_heatmap_color(node, colors) } else { colors.text_muted };

    let mut right_group = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(theme.spacing.xs))
        .child(secret_unlock_btn);

    if show_sizes && rename_draft.is_none() {
        right_group = right_group.child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(size_color)
                .child(size_label),
        );
    }

    let path_for_ctx = node.path.clone();
    let is_dir_for_ctx = node.is_dir();
    let ctx_cb_opt = callbacks.open_context_menu.clone();

    let mut row_div = div()
        .w_full()
        .h(px(theme.layout.tree_row_height))
        .pl(px(indent_px))
        .pr(px(theme.spacing.lg))
        .bg(row_bg)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.sm))
        .overflow_hidden()
        .whitespace_nowrap()
        .hover(move |s| s.bg(hover_bg));

    if let Some(ctx_cb) = ctx_cb_opt {
        row_div = row_div.on_mouse_down(
            gpui::MouseButton::Right,
            move |ev: &gpui::MouseDownEvent, win, cx| {
                cx.stop_propagation();
                let x = ev.position.x / px(1.0);
                let y = ev.position.y / px(1.0);
                ctx_cb(&path_for_ctx, is_dir_for_ctx, x, y, win, cx);
            },
        );
    }

    row_div
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.spacing.xs))
                .overflow_hidden()
                .child(chevron_el)
                .child(check_el)
                .child(leading_icon)
                .child(name_el)
                .child(count_chip),
        )
        .child(right_group)
}

fn render_inline_creating_row(
    creating: &CreatingEntryState,
    theme: &'static ThemeTokens,
) -> gpui::Div {
    let colors = &theme.colors;
    let icon = match creating.kind {
        CreateEntryKind::File => UiIcon::FileCode,
        CreateEntryKind::Folder => UiIcon::FolderOpen,
    };
    let prefix = if creating.parent_dir.is_empty() {
        "/".to_owned()
    } else {
        format!("{}/", creating.parent_dir)
    };

    div()
        .w_full()
        .h(px(26.0))
        .px(px(theme.spacing.lg))
        .bg(colors.bg_elevated)
        .border_b_1()
        .border_color(colors.cyan)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(theme.spacing.xs))
        .child(render_icon(icon, 13.0, colors.cyan))
        .child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(SharedString::from(prefix)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(60.0))
                .h(px(20.0))
                .px(px(theme.spacing.xs))
                .rounded(px(theme.radius.sm))
                .bg(colors.bg_app)
                .border_1()
                .border_color(colors.cyan)
                .flex()
                .items_center()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_primary)
                .child(SharedString::from(format!("{}▏", creating.draft_name))),
        )
        .child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child("↵ · Esc"),
        )
}

fn render_tree_context_menu_overlay(
    menu: &TreeContextMenuState,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> gpui::AnyElement {
    let colors = &theme.colors;
    let parent_dir = if menu.is_dir {
        menu.target_path.clone()
    } else {
        menu.target_path.rsplit_once('/').map_or_else(String::new, |(p, _)| p.to_owned())
    };
    let parent_for_folder = parent_dir.clone();
    let target_ren = menu.target_path.clone();
    let target_del = menu.target_path.clone();

    let mut card = div()
        .id("tree-context-menu-card")
        .on_mouse_down(gpui::MouseButton::Left, |_ev, _win, cx| {
            cx.stop_propagation();
        })
        .on_click(|_ev, _win, cx| {
            cx.stop_propagation();
        })
        .w(px(210.0))
        .p(px(theme.spacing.xs))
        .rounded(px(theme.radius.md))
        .bg(colors.bg_elevated)
        .border_1()
        .border_color(colors.border_active)
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(render_ctx_menu_item(
            "ctx-menu-new-file",
            UiIcon::Plus,
            labels.ctx_menu_new_file,
            "",
            false,
            theme,
            callbacks.start_create_file.clone(),
            parent_dir,
        ))
        .child(render_ctx_menu_item(
            "ctx-menu-new-folder",
            UiIcon::FolderOpen,
            labels.ctx_menu_new_folder,
            "",
            false,
            theme,
            callbacks.start_create_folder.clone(),
            parent_for_folder,
        ));

    if !menu.target_path.is_empty() {
        card = card
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(colors.border))
            .child(render_ctx_menu_item(
                "ctx-menu-rename",
                UiIcon::Pencil,
                labels.ctx_menu_rename,
                "F2",
                false,
                theme,
                callbacks.start_rename_path.clone(),
                target_ren,
            ))
            .child(render_ctx_menu_item(
                "ctx-menu-delete",
                UiIcon::Trash,
                labels.ctx_menu_delete,
                "Del",
                true,
                theme,
                callbacks.delete_path.clone(),
                target_del,
            ));
    }

    let menu_x = (menu.x - 48.0).clamp(8.0, 220.0);
    let menu_y = (menu.y - 40.0).clamp(8.0, 480.0);

    let mut backdrop = div()
        .id("tree-context-menu-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(div().absolute().left(px(menu_x)).top(px(menu_y)).child(card));

    if let Some(ref close_cb) = callbacks.close_context_menu {
        let cb = Arc::clone(close_cb);
        backdrop = backdrop.on_click(move |ev, w, c| cb(ev, w, c));
    }

    backdrop.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_ctx_menu_item(
    id: &'static str,
    icon: UiIcon,
    label: &'static str,
    shortcut: &'static str,
    is_danger: bool,
    theme: &'static ThemeTokens,
    callback: Option<TreePathHandler>,
    target_arg: String,
) -> gpui::Stateful<gpui::Div> {
    let colors = &theme.colors;
    let hover_bg = colors.bg_hover;
    let fg = if is_danger { colors.danger } else { colors.text_primary };
    let icon_col = if is_danger { colors.danger } else { colors.text_secondary };

    let mut row = div()
        .id(id)
        .w_full()
        .h(px(26.0))
        .px(px(theme.spacing.sm))
        .rounded(px(theme.radius.sm))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.spacing.sm))
                .child(render_icon(icon, 13.0, icon_col))
                .child(
                    div()
                        .font_family(crate::theme::FONT_FAMILY_UI)
                        .text_xs()
                        .text_color(fg)
                        .child(label),
                ),
        )
        .child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(shortcut),
        );

    if let Some(cb) = callback {
        row = row.on_click(move |_ev, win, cx| {
            cx.stop_propagation();
            cb(&target_arg, win, cx);
        });
    }
    row
}

fn build_tree_row_interactive_cells(
    row_idx: usize,
    node: &FlatTreeNode,
    is_focused: bool,
    rename_draft: Option<&str>,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> (gpui::Stateful<gpui::Div>, gpui::Stateful<gpui::Div>, gpui::Stateful<gpui::Div>) {
    let colors = &theme.colors;
    let is_dir = node.is_dir();
    let path_for_check = node.path.clone();
    let path_for_expand = node.path.clone();
    let path_for_label = node.path.clone();

    let (check_background, check_border, check_foreground) = match node.check_state {
        TriState::Checked => (colors.badge_accent.bg, colors.cyan, colors.cyan),
        TriState::Indeterminate => (colors.badge_warning.bg, colors.warning, colors.warning),
        TriState::Unchecked => (colors.bg_elevated, colors.border_active, colors.text_muted),
    };

    let mut chevron_el = div()
        .id(("tree-chevron", row_idx))
        .flex_shrink_0()
        .w(px(theme.layout.tree_chevron_width))
        .h(px(theme.layout.tree_chevron_width))
        .flex()
        .items_center()
        .justify_center();
    if is_dir {
        let chev_icon = if node.is_expanded { UiIcon::ChevronDown } else { UiIcon::ChevronRight };
        chevron_el = chevron_el.child(render_icon(chev_icon, 12.0, colors.text_muted));
        if let Some(ref expand_fn) = callbacks.toggle_expand {
            let cb = Arc::clone(expand_fn);
            chevron_el = chevron_el.cursor_pointer().on_click(move |_ev, win, cx| {
                cb(&path_for_expand, win, cx);
            });
        }
    }

    let mut check_el = render_vector_checkbox(
        node.check_state == TriState::Checked,
        node.check_state == TriState::Indeterminate,
        theme.layout.tree_checkbox_size,
        check_background,
        check_border,
        check_foreground,
        theme.radius.sm,
    )
    .id(("tree-check", row_idx))
    .cursor_pointer();
    if let Some(ref check_fn) = callbacks.toggle_check {
        let cb = Arc::clone(check_fn);
        check_el = check_el.on_click(move |_ev, win, cx| {
            cb(&path_for_check, is_dir, win, cx);
        });
    }

    if let Some(draft) = rename_draft {
        let rename_box = div()
            .id(("tree-inline-rename-cell", row_idx))
            .flex_1()
            .min_w(px(96.0))
            .h(px(20.0))
            .px(px(theme.spacing.xs))
            .rounded(px(theme.radius.sm))
            .border_1()
            .border_color(colors.cyan)
            .bg(colors.bg_app)
            .flex()
            .items_center()
            .font_family(crate::theme::FONT_FAMILY_MONO)
            .text_xs()
            .text_color(colors.text_primary)
            .child(SharedString::from(format!("{draft}▏")));
        return (chevron_el, check_el, rename_box);
    }

    let mut name_el = div()
        .id(("tree-label", row_idx))
        .overflow_hidden()
        .whitespace_nowrap()
        .cursor_pointer()
        .font_family(if is_dir {
            crate::theme::FONT_FAMILY_UI
        } else {
            crate::theme::FONT_FAMILY_MONO
        })
        .text_xs()
        .text_color(if is_dir || is_focused { colors.text_primary } else { colors.text_secondary })
        .child(SharedString::from(node.display_name.clone()));

    if is_dir {
        if let Some(ref folder_click_fn) = callbacks.click_folder_label {
            let cb = Arc::clone(folder_click_fn);
            name_el = name_el.on_click(move |_ev, win, cx| {
                cb(&path_for_label, win, cx);
            });
        } else if let Some(ref expand_fn) = callbacks.toggle_expand {
            let cb = Arc::clone(expand_fn);
            name_el = name_el.on_click(move |_ev, win, cx| {
                cb(&path_for_label, win, cx);
            });
        }
    } else if let Some(ref select_fn) = callbacks.select_file {
        let cb = Arc::clone(select_fn);
        name_el = name_el.on_click(move |_ev, win, cx| {
            cb(row_idx, &path_for_label, win, cx);
        });
    } else if let Some(ref check_fn) = callbacks.toggle_check {
        let cb = Arc::clone(check_fn);
        name_el = name_el.on_click(move |_ev, win, cx| {
            cb(&path_for_label, false, win, cx);
        });
    }

    (chevron_el, check_el, name_el)
}

fn render_node_metadata(
    row_idx: usize,
    node: &FlatTreeNode,
    auto_dep_depth: Option<u8>,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    on_secret: Option<TreePathHandler>,
) -> (gpui::AnyElement, gpui::AnyElement, SharedString, gpui::AnyElement) {
    let colors = &theme.colors;
    match &node.kind {
        TreeNodeKind::Directory { file_count, selected_count, size_bytes } => {
            let folder_icon = if node.is_expanded { UiIcon::FolderOpen } else { UiIcon::Folder };
            let folder_glyph =
                render_icon(folder_icon, 14.0, colors.text_secondary).into_any_element();
            let count_chip = div()
                .flex_shrink_0()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(format!("{selected_count}/{file_count}"))
                .into_any_element();
            let size_str = SharedString::from(format_bytes_human(*size_bytes));
            (folder_glyph, count_chip, size_str, div().into_any_element())
        }
        TreeNodeKind::File { kind, size_bytes, is_secret_unlocked, .. } => {
            let dot_color = colors.color_for_file_kind(*kind);
            let file_icon = match kind {
                FileKind::Secret => {
                    if *is_secret_unlocked {
                        UiIcon::Unlock
                    } else {
                        UiIcon::Lock
                    }
                }
                FileKind::Documentation | FileKind::Configuration => UiIcon::FileText,
                FileKind::SourceCode | FileKind::Binary | FileKind::SymlinkSkipped => {
                    UiIcon::FileCode
                }
            };
            let file_dot = render_icon(file_icon, 13.0, dot_color).into_any_element();
            let tag_chip = match kind {
                FileKind::Secret => Badge::new(labels.tag_secret, BadgeVariant::Danger)
                    .with_theme(theme)
                    .into_any_element(),
                FileKind::Binary => Badge::new(labels.tag_binary, BadgeVariant::Warning)
                    .with_theme(theme)
                    .into_any_element(),
                FileKind::SymlinkSkipped => Badge::new(labels.tag_symlink, BadgeVariant::Neutral)
                    .with_theme(theme)
                    .into_any_element(),
                FileKind::SourceCode | FileKind::Configuration | FileKind::Documentation => {
                    if let Some(depth) = auto_dep_depth {
                        let dep_text = if depth > 1 {
                            format!("{}·{depth}", labels.tag_auto_dep)
                        } else {
                            labels.tag_auto_dep.to_owned()
                        };
                        Badge::new(dep_text, BadgeVariant::Accent)
                            .with_theme(theme)
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }
                }
            };
            let size_str = SharedString::from(format_bytes_human(*size_bytes));
            let secret_btn = if *kind == FileKind::Secret
                && let Some(secret_fn) = on_secret
            {
                let path_clone = node.path.clone();
                let label = if *is_secret_unlocked {
                    labels.secret_unlocked_session
                } else {
                    labels.secret_locked
                };
                UiButton::new(("secret-unlock", row_idx), label)
                    .variant(if *is_secret_unlocked {
                        ButtonVariant::Danger
                    } else {
                        ButtonVariant::Secondary
                    })
                    .with_theme(theme)
                    .on_click(move |_ev, win, cx| secret_fn(&path_clone, win, cx))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            (file_dot, tag_chip, size_str, secret_btn)
        }
    }
}

#[inline]
const fn node_size_heatmap_color(node: &FlatTreeNode, colors: &ColorTokens) -> gpui::Rgba {
    match node.kind {
        TreeNodeKind::Directory { .. } => colors.text_muted,
        TreeNodeKind::File { size_bytes, .. } => {
            if size_bytes > HEATMAP_HEAVY_BYTES {
                colors.kind_rust
            } else if size_bytes >= HEATMAP_WARN_BYTES {
                colors.warning
            } else {
                colors.text_muted
            }
        }
    }
}
