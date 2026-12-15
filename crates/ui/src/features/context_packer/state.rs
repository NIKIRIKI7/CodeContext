use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use core::packing::aggregates::pack_result::PackResult;
use core::packing::aggregates::project::{Project, compare_paths_folders_first};
use core::packing::ports::clipboard::{ClipboardPort, ClipboardPortError};
use core::packing::services::intelligence::dependency_resolver::DependencyResolver;
use core::packing::services::pack_service::PackServiceError;
use core::packing::values::context_request::{ContextRequestResolution, RequestSelectionStrategy};
use core::packing::values::dependency_graph::{DependencyClosureReport, DependencyGraph};
use core::preset::models::preset::{DependencyExpansionConfig, Preset};
use core::preset::models::resolution::ResolvedConfig;
use core::preset::ports::config_repo::ConfigPortError;
use core::shared_kernel::execution::cancel_token::CancelToken;
use core::shared_kernel::fs::file_kind::split_file_name_and_ext;
use di::AppContainer;

use crate::features::context_packer::components::file_tree::{
    CreatingEntryState, FlatTreeProjection, TreeContextMenuState, TreeSortMode, TriState,
};
use core::preset::models::template::{PackContentMode, PromptCategory};

use crate::features::context_packer::components::filter_modal::{
    ExtensionFilterMode, RegexTargetScope,
};
use crate::features::context_packer::components::rules_editor::{
    DependencyConfigAction, RuleToggleKind,
};
use crate::locale::AppLocale;
use crate::shared::containers::virtual_text::VirtualTextBuffer;
use crate::shared::primitives::warning_banner::WarningBannerItem;

mod filters;
mod navigation;
mod prompts;
mod request;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PackerUiStatus {
    pub copied_recently: bool,
    pub warnings_dismissed: bool,
    pub search_focused: bool,
    pub regex_filter_open: bool,
    pub filters_popover_open: bool,
    pub meta_modal_requested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ModalInputFocus {
    #[default]
    None,
    FolderName,
    RegexPattern,
    RegexTemplateName,
    CustomExtension,
    PromptCategory,
    PromptTitle,
    PromptDraft,
}

#[derive(Debug, Clone)]
pub struct ContextPackerState {
    container: AppContainer,
    project_root: Option<PathBuf>,
    resolved_config: ResolvedConfig,
    project: Option<Project>,
    discovered_ext_counts: BTreeMap<String, usize>,
    discovered_top_folders: Vec<String>,
    hydrated_cache: Vec<(String, String)>,
    dependency_graph: DependencyGraph,
    last_dep_closure: DependencyClosureReport,
    pack_result: Option<PackResult>,
    tree_projection: FlatTreeProjection,
    focused_tree_index: Option<usize>,
    sort_mode: TreeSortMode,
    ext_filter_mode: ExtensionFilterMode,
    extension_input_draft: String,
    regex_scope: RegexTargetScope,
    folder_input_draft: String,
    new_prompt_category: PromptCategory,
    prompt_category_draft: String,
    prompt_title_draft: String,
    prompt_input_draft: String,
    regex_draft: String,
    regex_name_draft: String,
    regex_is_valid: bool,
    modal_input_focus: ModalInputFocus,
    prompt_modal_open: bool,
    prompt_category_filter: Option<PromptCategory>,
    tree_context_menu: Option<TreeContextMenuState>,
    last_tree_click: Option<(String, std::time::Instant)>,
    creating_entry: Option<CreatingEntryState>,
    user_created_dirs: HashSet<String>,
    renaming_path: Option<(String, String)>,
    editing_preview_line: Option<(usize, String)>,
    split_ratio: f32,
    resizing_split: bool,
    request_modal_open: bool,
    request_raw_input: String,
    request_resolution: ContextRequestResolution,
    request_strategy: RequestSelectionStrategy,
    request_ambiguous_choices: BTreeMap<String, String>,
    pending_tree_scroll: Cell<Option<usize>>,
    pending_preview_scroll: Cell<Option<usize>>,
    collapsed_dirs: HashSet<String>,
    search_query: String,
    preview_buffer: VirtualTextBuffer,
    active_chunk_index: usize,
    ui_status: PackerUiStatus,
    cancel_token: CancelToken,
    scan_generation: u64,
}

impl ContextPackerState {
    pub fn new(container: AppContainer, initial_project_root: Option<PathBuf>) -> Self {
        let resolved_config =
            container.preset_service().resolve_project_config(initial_project_root.as_deref());
        let mut state = Self {
            container,
            project_root: None,
            resolved_config,
            project: None,
            discovered_ext_counts: BTreeMap::new(),
            discovered_top_folders: Vec::new(),
            hydrated_cache: Vec::new(),
            dependency_graph: DependencyGraph::default(),
            last_dep_closure: DependencyClosureReport::default(),
            pack_result: None,
            tree_projection: FlatTreeProjection::default(),
            focused_tree_index: None,
            sort_mode: TreeSortMode::default(),
            ext_filter_mode: ExtensionFilterMode::default(),
            extension_input_draft: String::new(),
            regex_scope: RegexTargetScope::default(),
            folder_input_draft: String::new(),
            new_prompt_category: PromptCategory::Custom,
            prompt_category_draft: String::new(),
            prompt_title_draft: String::new(),
            prompt_input_draft: String::new(),
            regex_draft: String::new(),
            regex_name_draft: String::new(),
            regex_is_valid: true,
            modal_input_focus: ModalInputFocus::None,
            prompt_modal_open: false,
            prompt_category_filter: None,
            tree_context_menu: None,
            last_tree_click: None,
            creating_entry: None,
            user_created_dirs: HashSet::new(),
            renaming_path: None,
            editing_preview_line: None,
            split_ratio: crate::theme::DEFAULT_LAYOUT.packer_split_ratio,
            resizing_split: false,
            request_modal_open: false,
            request_raw_input: String::new(),
            request_resolution: ContextRequestResolution::default(),
            request_strategy: RequestSelectionStrategy::ReplaceSelection,
            request_ambiguous_choices: BTreeMap::new(),
            pending_tree_scroll: Cell::new(None),
            pending_preview_scroll: Cell::new(None),
            collapsed_dirs: HashSet::new(),
            search_query: String::new(),
            preview_buffer: VirtualTextBuffer::default(),
            active_chunk_index: 0,
            ui_status: PackerUiStatus::default(),
            cancel_token: CancelToken::new(),
            scan_generation: 0,
        };
        if let Some(root) = initial_project_root {
            let _ = state.open_project(root);
        }
        state
    }

    pub fn open_project(&mut self, project_root: PathBuf) -> Result<(), PackServiceError> {
        let t_cfg = std::time::Instant::now();
        self.cancel_token.cancel();
        self.cancel_token = CancelToken::new();
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.ui_status = PackerUiStatus::default();
        self.focused_tree_index = None;
        self.discovered_ext_counts.clear();
        self.discovered_top_folders.clear();
        self.folder_input_draft.clear();
        self.extension_input_draft.clear();
        self.prompt_category_draft.clear();
        self.prompt_title_draft.clear();
        self.prompt_input_draft.clear();
        self.regex_name_draft.clear();
        self.modal_input_focus = ModalInputFocus::None;
        self.prompt_modal_open = false;
        self.tree_context_menu = None;
        self.last_tree_click = None;
        self.creating_entry = None;
        self.user_created_dirs.clear();
        self.renaming_path = None;
        self.editing_preview_line = None;
        self.request_modal_open = false;
        self.request_raw_input.clear();
        self.request_resolution = ContextRequestResolution::default();
        self.request_ambiguous_choices.clear();
        self.pending_tree_scroll.set(Some(0));
        self.pending_preview_scroll.set(Some(0));
        self.search_query.clear();
        self.collapsed_dirs.clear();
        self.resolved_config =
            self.container.preset_service().resolve_project_config(Some(&project_root));
        if project_root.is_dir()
            && let Ok(updated_global) =
                self.container.preset_service().record_recent_project(&project_root)
        {
            self.resolved_config.global_config = updated_global;
        }
        self.container.telemetry().record_timed(
            "config",
            "resolve_cascade",
            t_cfg.elapsed(),
            format!(
                "origin={:?} · warnings={}",
                self.resolved_config.origin,
                self.resolved_config.warnings.len()
            ),
        );
        self.sync_filter_controls_from_preset();
        self.project_root = Some(project_root);
        self.rescan_current_project()
    }

    pub fn rescan_current_project(&mut self) -> Result<(), PackServiceError> {
        let Some(ref root) = self.project_root else {
            return Ok(());
        };
        self.cancel_token.cancel();
        let token = CancelToken::new();
        self.cancel_token = token.clone();
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.ui_status.copied_recently = false;

        let previous_deselected: HashSet<String> =
            self.project.as_ref().filter(|p| p.root() == root.as_path()).map_or_default(|p| {
                p.entries().iter().filter(|e| !e.is_selected).map(|e| e.rel_path.clone()).collect()
            });

        let preset = self.resolved_config.effective_preset.clone();
        let from_untrusted = self.resolved_config.from_untrusted_project_config();
        let t_scan = std::time::Instant::now();
        let mut indexed_project =
            self.container.pack_service().index_project(root, preset, from_untrusted, &token)?;
        self.container.telemetry().record_timed(
            "scan",
            "index_project",
            t_scan.elapsed(),
            format!(
                "{} files · {} anomalies · rules={}",
                indexed_project.entries().len(),
                indexed_project.anomalies().len(),
                self.active_custom_filter_rules_count()
            ),
        );

        if self.discovered_ext_counts.is_empty()
            || (self.resolved_config.effective_preset.filters.include_extensions.is_empty()
                && self.resolved_config.effective_preset.filters.exclude_extensions.is_empty())
        {
            self.discovered_ext_counts.clear();
            for entry in indexed_project.entries() {
                if let (_, Some(ext)) = split_file_name_and_ext(&entry.rel_path) {
                    *self.discovered_ext_counts.entry(ext.to_ascii_lowercase()).or_insert(0) += 1;
                }
            }
        }
        for entry in indexed_project.entries() {
            if let Some((top_dir, _)) = entry.rel_path.split_once('/')
                && !top_dir.is_empty()
                && !self.discovered_top_folders.iter().any(|d| d == top_dir)
            {
                self.discovered_top_folders.push(top_dir.to_owned());
            }
        }

        for rel_path in &previous_deselected {
            let _ = indexed_project.set_file_selected(rel_path, false);
        }

        let t_hyd = std::time::Instant::now();
        self.populate_hydrated_cache_from_project(&indexed_project, &token);
        let hydrated_bytes: usize = self.hydrated_cache.iter().map(|(_, c)| c.len()).sum();
        self.container.telemetry().record_timed(
            "hydrate",
            "read_disk_files",
            t_hyd.elapsed(),
            format!(
                "{} text files · {}",
                self.hydrated_cache.len(),
                crate::theme::format_bytes_human(hydrated_bytes as u64)
            ),
        );

        self.dependency_graph = self
            .container
            .pack_service()
            .build_dependency_graph(&indexed_project, &self.hydrated_cache);
        let dep_cfg = self.resolved_config.effective_preset.dependencies.clone();
        self.last_dep_closure = DependencyResolver::sync_project_auto_dependencies(
            &mut indexed_project,
            &self.dependency_graph,
            &dep_cfg,
        );
        let t_pack = std::time::Instant::now();
        let packed = self.container.pack_service().pack_from_hydrated_cache_with_graph(
            &indexed_project,
            &self.resolved_config.effective_preset,
            &self.hydrated_cache,
            Some(&self.dependency_graph),
            0,
            &[],
        );
        self.container.telemetry().record_timed(
            "pack",
            "assemble_buffer",
            t_pack.elapsed(),
            format!(
                "{} files · {} · {} vol",
                packed.packed_files_count,
                crate::theme::format_bytes_human(packed.total_bytes as u64),
                packed.chunks.len()
            ),
        );
        self.project = Some(indexed_project);
        self.apply_pack_result(packed);
        self.rebuild_tree_projection();
        Ok(())
    }

    pub fn sync_with_disk_if_changed(&mut self) -> bool {
        let Some(ref root) = self.project_root.clone() else {
            return false;
        };
        let token = CancelToken::new();
        let preset = self.resolved_config.effective_preset.clone();
        let from_untrusted = self.resolved_config.from_untrusted_project_config();
        let Ok(fresh_project) =
            self.container.pack_service().index_project(root, preset, from_untrusted, &token)
        else {
            return false;
        };

        let is_unchanged = self.project.as_ref().is_some_and(|curr| {
            curr.entries().len() == fresh_project.entries().len()
                && curr.entries().iter().zip(fresh_project.entries().iter()).all(|(a, b)| {
                    a.rel_path == b.rel_path && a.size_bytes == b.size_bytes && a.kind == b.kind
                })
        });

        if is_unchanged {
            return false;
        }

        let _ = self.rescan_current_project();
        true
    }

    pub fn apply_indexed_and_packed(
        &mut self,
        project: Project,
        pack_result: PackResult,
        hydrated_files: Vec<(String, String)>,
    ) {
        self.hydrated_cache = hydrated_files;
        self.hydrated_cache.sort_unstable_by(|a, b| compare_paths_folders_first(&a.0, &b.0));
        self.dependency_graph =
            self.container.pack_service().build_dependency_graph(&project, &self.hydrated_cache);
        self.project = Some(project);
        self.apply_pack_result(pack_result);
        self.rebuild_tree_projection();
    }

    pub fn toggle_tree_node_checkbox(&mut self, path: &str, is_dir: bool) -> usize {
        self.ui_status.copied_recently = false;
        let target_select = self
            .tree_projection
            .visible_nodes()
            .iter()
            .find(|n| n.path == path && n.is_dir() == is_dir)
            .is_none_or(|n| n.check_state.next_target_selection());

        if is_dir {
            self.set_directory_selected(path, target_select)
        } else {
            usize::from(self.set_file_selected(path, target_select))
        }
    }

    pub fn toggle_select_all_files(&mut self) -> usize {
        let target_select = self.tree_projection.master_check_state() != TriState::Checked;
        self.set_directory_selected("", target_select)
    }

    pub fn set_directory_selected(&mut self, dir_prefix: &str, selected: bool) -> usize {
        let changed = {
            let Some(ref mut project) = self.project else {
                return 0;
            };
            project.set_directory_selected(dir_prefix, selected)
        };
        if changed > 0 {
            self.ui_status.copied_recently = false;
            self.sync_dependency_expansion();
            self.rebuild_tree_projection();
            self.repack_from_memory_cache();
        }
        changed
    }

    pub fn set_file_selected(&mut self, rel_path: &str, selected: bool) -> bool {
        let changed = {
            let Some(ref mut project) = self.project else {
                return false;
            };
            project.set_file_selected(rel_path, selected)
        };
        if changed {
            self.ui_status.copied_recently = false;
            self.sync_dependency_expansion();
            self.rebuild_tree_projection();
            self.repack_from_memory_cache();
        }
        changed
    }

    pub fn toggle_directory_expanded(&mut self, dir_path: &str) {
        if !self.collapsed_dirs.remove(dir_path) {
            self.collapsed_dirs.insert(dir_path.to_owned());
        }
        self.rebuild_tree_projection();
        if let Some(idx) = self
            .tree_projection
            .visible_nodes()
            .iter()
            .position(|n| n.is_dir() && n.path == dir_path)
        {
            self.focused_tree_index = Some(idx);
        }
    }

    #[inline]
    pub fn are_all_dirs_collapsed(&self) -> bool {
        !self.collapsed_dirs.is_empty()
    }

    pub fn toggle_expand_collapse_all(&mut self) {
        if self.collapsed_dirs.is_empty() {
            self.collapse_all_directories();
        } else {
            self.expand_all_directories();
        }
    }

    pub fn expand_all_directories(&mut self) {
        if !self.collapsed_dirs.is_empty() {
            self.collapsed_dirs.clear();
            self.rebuild_tree_projection();
        }
    }

    pub fn collapse_all_directories(&mut self) {
        let Some(ref project) = self.project else {
            return;
        };
        for entry in project.entries() {
            for (pos, ch) in entry.rel_path.char_indices() {
                if ch == '/'
                    && pos > 0
                    && let Some(dir) = entry.rel_path.get(..pos)
                {
                    self.collapsed_dirs.insert(dir.to_owned());
                }
            }
        }
        self.rebuild_tree_projection();
    }

    pub fn set_search_query(&mut self, query: String) {
        self.search_query = query;
        self.rebuild_tree_projection();
    }

    pub fn append_search_char(&mut self, ch: char) {
        self.ui_status.search_focused = true;
        self.search_query.push(ch);
        self.rebuild_tree_projection();
    }

    pub fn pop_search_char(&mut self) -> bool {
        if self.search_query.pop().is_some() {
            self.rebuild_tree_projection();
            return true;
        }
        false
    }

    pub fn clear_search_query(&mut self) {
        self.ui_status.search_focused = false;
        if !self.search_query.is_empty() {
            self.search_query.clear();
            self.rebuild_tree_projection();
        }
    }

    #[inline]
    pub const fn set_search_focused(&mut self, focused: bool) {
        self.ui_status.search_focused = focused;
    }

    #[inline]
    pub const fn request_open_meta_modal(&mut self) {
        self.ui_status.meta_modal_requested = true;
    }

    #[inline]
    pub const fn take_meta_modal_request(&mut self) -> bool {
        let requested = self.ui_status.meta_modal_requested;
        self.ui_status.meta_modal_requested = false;
        requested
    }

    #[inline]
    pub const fn split_ratio(&self) -> f32 {
        self.split_ratio
    }

    #[inline]
    pub const fn set_split_ratio(&mut self, ratio: f32) {
        let min = crate::theme::DEFAULT_LAYOUT.split_ratio_min;
        let max = crate::theme::DEFAULT_LAYOUT.split_ratio_max;
        self.split_ratio = if ratio < min {
            min
        } else if ratio > max {
            max
        } else {
            ratio
        };
    }

    #[inline]
    pub const fn is_resizing_split(&self) -> bool {
        self.resizing_split
    }

    #[inline]
    pub const fn set_resizing_split(&mut self, resizing: bool) {
        self.resizing_split = resizing;
    }

    pub fn toggle_rule(&mut self, kind: RuleToggleKind) {
        self.ui_status.copied_recently = false;
        let preset = &mut self.resolved_config.effective_preset;
        let requires_disk_walk = match kind {
            RuleToggleKind::RespectGitignore => {
                preset.respect_gitignore = !preset.respect_gitignore;
                true
            }
            RuleToggleKind::FollowSymlinks => {
                preset.follow_symlinks = !preset.follow_symlinks;
                true
            }
            RuleToggleKind::MinifyCode => {
                preset.minify_code = !preset.minify_code;
                false
            }
            RuleToggleKind::NormalizeLineEndings => {
                preset.normalize_line_endings = !preset.normalize_line_endings;
                false
            }
            RuleToggleKind::IncludeFileTree => {
                preset.template.include_file_tree = !preset.template.include_file_tree;
                false
            }
        };

        if requires_disk_walk {
            let _ = self.rescan_current_project();
        } else {
            self.repack_from_memory_cache();
        }
    }

    #[inline]
    pub const fn pack_content_mode(&self) -> PackContentMode {
        self.resolved_config.effective_preset.template.pack_content_mode
    }

    pub fn set_pack_content_mode(&mut self, mode: PackContentMode) {
        if self.resolved_config.effective_preset.template.pack_content_mode == mode {
            return;
        }
        self.ui_status.copied_recently = false;
        self.resolved_config.effective_preset.template.pack_content_mode = mode;
        self.active_chunk_index = 0;
        self.repack_from_memory_cache();
    }

    #[inline]
    pub const fn dependency_config(&self) -> &DependencyExpansionConfig {
        &self.resolved_config.effective_preset.dependencies
    }

    pub fn set_dependency_expansion_config(&mut self, config: DependencyExpansionConfig) {
        self.ui_status.copied_recently = false;
        self.resolved_config.effective_preset.dependencies = config;
        self.sync_dependency_expansion();
        self.rebuild_tree_projection();
        self.repack_from_memory_cache();
    }

    pub fn toggle_dependency_expansion(&mut self) {
        self.apply_dependency_config_action(DependencyConfigAction::ToggleEnabled);
    }

    pub fn apply_dependency_config_action(&mut self, action: DependencyConfigAction) {
        self.ui_status.copied_recently = false;
        let deps = &mut self.resolved_config.effective_preset.dependencies;
        match action {
            DependencyConfigAction::ToggleEnabled => deps.enabled = !deps.enabled,
            DependencyConfigAction::SetMaxDepth(d) => deps.max_depth = d,
            DependencyConfigAction::SetDirection(dir) => deps.direction = dir,
            DependencyConfigAction::SetRenderMode(mode) => deps.render_mode = mode,
        }
        self.sync_dependency_expansion();
        self.rebuild_tree_projection();
        self.repack_from_memory_cache();
    }

    #[inline]
    pub const fn last_dependency_closure(&self) -> &DependencyClosureReport {
        &self.last_dep_closure
    }

    #[inline]
    pub fn auto_dependency_count(&self) -> usize {
        self.project.as_ref().map_or(0, Project::auto_dependency_count)
    }

    fn sync_dependency_expansion(&mut self) {
        let Some(ref mut project) = self.project else {
            self.last_dep_closure = DependencyClosureReport::default();
            return;
        };
        let dep_cfg = &self.resolved_config.effective_preset.dependencies;
        self.last_dep_closure = DependencyResolver::sync_project_auto_dependencies(
            project,
            &self.dependency_graph,
            dep_cfg,
        );
    }

    pub fn set_max_chunk_bytes(&mut self, max_chunk_bytes: Option<usize>) {
        self.ui_status.copied_recently = false;
        self.resolved_config.effective_preset.template.max_chunk_bytes = max_chunk_bytes;
        self.active_chunk_index = 0;
        self.repack_from_memory_cache();
    }

    pub fn select_preset(&mut self, preset_name: &str) -> Result<(), ConfigPortError> {
        let updated_global = self.container.preset_service().switch_active_preset(preset_name)?;
        self.resolved_config.effective_preset = updated_global.active_preset();
        self.resolved_config.global_config = updated_global;
        let _ = self.rescan_current_project();
        Ok(())
    }

    pub fn cycle_next_preset(&mut self) -> Result<(), ConfigPortError> {
        let presets = &self.resolved_config.global_config.presets;
        if presets.len() <= 1 {
            return self.save_current_preset_globally();
        }
        let current_name = &self.resolved_config.effective_preset.name;
        let curr_idx =
            presets.iter().position(|p| p.name.eq_ignore_ascii_case(current_name)).unwrap_or(0);
        let next_idx = (curr_idx + 1) % presets.len();
        if let Some(next_preset) = presets.get(next_idx) {
            let target_name = next_preset.name.clone();
            return self.select_preset(&target_name);
        }
        Ok(())
    }

    pub fn save_current_preset_globally(&mut self) -> Result<(), ConfigPortError> {
        let preset = self.resolved_config.effective_preset.clone();
        let updated_global = self.container.preset_service().save_preset_globally(preset, true)?;
        self.resolved_config.global_config = updated_global;
        if self.resolved_config.origin
            == core::preset::models::resolution::ConfigOrigin::BuiltInDefault
        {
            self.resolved_config.origin =
                core::preset::models::resolution::ConfigOrigin::GlobalUserConfig;
        }
        Ok(())
    }

    pub fn save_current_preset_to_project(&mut self) -> Result<(), ConfigPortError> {
        let Some(ref root) = self.project_root else {
            return Ok(());
        };
        self.container
            .preset_service()
            .save_preset_to_project(root, &self.resolved_config.effective_preset)?;
        self.resolved_config.origin =
            core::preset::models::resolution::ConfigOrigin::LocalProjectOverride;
        Ok(())
    }

    pub fn select_chunk(&mut self, chunk_index: usize) {
        let Some(ref pack_res) = self.pack_result else {
            return;
        };
        if let Some(chunk) = pack_res.chunks.get(chunk_index) {
            self.active_chunk_index = chunk_index;
            self.ui_status.copied_recently = false;
            self.preview_buffer = VirtualTextBuffer::new(chunk.content.as_str());
        }
    }

    pub fn copy_active_chunk_to_clipboard(&mut self) -> Result<usize, ClipboardPortError> {
        let text_to_copy = self
            .pack_result
            .as_ref()
            .and_then(|res| res.chunks.get(self.active_chunk_index))
            .map_or_else(|| self.preview_buffer.as_str(), |c| c.content.as_str());
        let t_clip = std::time::Instant::now();
        let bytes_len = text_to_copy.len();
        self.container.clipboard().copy_text(text_to_copy)?;
        self.container.telemetry().record_timed(
            "clipboard",
            "copy_context",
            t_clip.elapsed(),
            format!(
                "vol {}/{} · {}",
                self.active_chunk_index + 1,
                self.pack_result.as_ref().map_or(1, |r| r.chunks.len()),
                crate::theme::format_bytes_human(bytes_len as u64)
            ),
        );
        self.ui_status.copied_recently = true;
        Ok(bytes_len)
    }

    #[inline]
    pub const fn dismiss_warnings(&mut self) {
        self.ui_status.warnings_dismissed = true;
    }

    #[inline]
    pub fn active_banner_items(&self) -> Vec<WarningBannerItem> {
        self.active_banner_items_localized(AppLocale::Ru)
    }

    pub fn active_banner_items_localized(&self, locale: AppLocale) -> Vec<WarningBannerItem> {
        if self.ui_status.warnings_dismissed {
            return Vec::new();
        }
        let mut items: Vec<WarningBannerItem> = self
            .resolved_config
            .warnings
            .iter()
            .map(|w| WarningBannerItem::from_config_warning_localized(w, locale))
            .collect();

        if let Some(ref pack_res) = self.pack_result {
            for anomaly in &pack_res.anomalies {
                items.push(WarningBannerItem::from_anomaly_localized(anomaly, locale));
            }
        } else if let Some(ref proj) = self.project {
            for anomaly in proj.anomalies() {
                items.push(WarningBannerItem::from_anomaly_localized(anomaly, locale));
            }
        }
        items
    }

    pub fn repack_from_memory_cache(&mut self) {
        let t_repack = std::time::Instant::now();
        let preset = &self.resolved_config.effective_preset;
        if let Some(ref project) = self.project {
            let result = self.container.pack_service().pack_from_hydrated_cache_with_graph(
                project,
                preset,
                &self.hydrated_cache,
                Some(&self.dependency_graph),
                0,
                &[],
            );
            self.container.telemetry().record_timed(
                "pack",
                "repack_memory",
                t_repack.elapsed(),
                format!(
                    "{} selected · {}",
                    result.packed_files_count,
                    crate::theme::format_bytes_human(result.total_bytes as u64)
                ),
            );
            self.apply_pack_result(result);
        } else if preset.template.pack_content_mode == PackContentMode::PromptsOnly {
            let result = self.container.pack_service().pack_prompts_only(preset);
            self.apply_pack_result(result);
        }
    }

    fn populate_hydrated_cache_from_project(&mut self, project: &Project, token: &CancelToken) {
        if let Ok(pairs) = self.container.pack_service().hydrate_selectable_files(project, token) {
            self.hydrated_cache = pairs;
        }
    }

    fn apply_pack_result(&mut self, result: PackResult) {
        let chunk_idx = self.active_chunk_index.min(result.chunks.len().saturating_sub(1));
        self.active_chunk_index = chunk_idx;
        let active_text = result.chunks.get(chunk_idx).map_or("", |c| c.content.as_str());
        self.preview_buffer = VirtualTextBuffer::new(active_text);
        self.pack_result = Some(result);
    }

    fn rebuild_tree_projection(&mut self) {
        if let Some(ref proj) = self.project {
            let t_tree = std::time::Instant::now();
            self.tree_projection = FlatTreeProjection::build_with_mode_and_dirs(
                proj,
                &self.collapsed_dirs,
                &self.search_query,
                self.sort_mode,
                &self.user_created_dirs,
            );
            self.container.telemetry().record_timed(
                "tree",
                "build_projection",
                t_tree.elapsed(),
                format!(
                    "{} visible nodes · {}/{} selected",
                    self.tree_projection.visible_nodes().len(),
                    self.tree_projection.selected_files(),
                    self.tree_projection.total_indexed_files()
                ),
            );
        } else {
            self.tree_projection = FlatTreeProjection::default();
        }
        let len = self.tree_projection.visible_nodes().len();
        if len == 0 {
            self.focused_tree_index = None;
        } else if let Some(idx) = self.focused_tree_index
            && idx >= len
        {
            self.focused_tree_index = Some(len - 1);
        }
    }

    #[inline]
    pub fn project_root(&self) -> Option<&Path> {
        self.project_root.as_deref()
    }

    #[inline]
    pub const fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    #[inline]
    pub const fn resolved_config(&self) -> &ResolvedConfig {
        &self.resolved_config
    }

    #[inline]
    pub const fn effective_preset(&self) -> &Preset {
        &self.resolved_config.effective_preset
    }

    #[inline]
    pub const fn pack_result(&self) -> Option<&PackResult> {
        self.pack_result.as_ref()
    }

    #[inline]
    pub const fn tree_projection(&self) -> &FlatTreeProjection {
        &self.tree_projection
    }

    #[inline]
    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    #[inline]
    pub const fn preview_buffer(&self) -> &VirtualTextBuffer {
        &self.preview_buffer
    }

    #[inline]
    pub const fn active_chunk_index(&self) -> usize {
        self.active_chunk_index
    }

    #[inline]
    pub const fn ui_status(&self) -> PackerUiStatus {
        self.ui_status
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::fs;

    use core::packing::ports::clipboard::ClipboardPort as _;
    use core::packing::values::context_request::RequestSelectionStrategy;
    use core::preset::models::template::PackContentMode;
    use di::AppContainer;
    use tempfile::TempDir;

    use super::ContextPackerState;

    #[test]
    fn ai_file_request_flow_disambiguates_switches_from_tree_only_and_copies_to_clipboard() {
        let temp = TempDir::new().unwrap();
        let cfg_path = temp.path().join("global/config.json");
        let root = temp.path().join("repo");
        fs::create_dir_all(root.join("src/a")).unwrap();
        fs::create_dir_all(root.join("src/b")).unwrap();
        fs::write(root.join("src/a/mod.rs"), "pub fn alpha() {}\n").unwrap();
        fs::write(root.join("src/b/mod.rs"), "pub fn beta() {}\n").unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join(".env"), "API_KEY=secret\n").unwrap();

        let container = AppContainer::for_testing(cfg_path);
        let mut state = ContextPackerState::new(container.clone(), Some(root));
        state.set_pack_content_mode(PackContentMode::TreeOnly);
        state.set_request_modal_open(true);

        let ai_msg = concat!(
            "=== REQUEST FILES ===\n",
            "src/main.rs:1-5\n",
            "mod.rs\n",
            ".env\n",
            "../../etc/passwd\n",
            "=== END REQUEST ===\n"
        );
        container.clipboard().copy_text(ai_msg).unwrap();
        state.load_request_from_clipboard();

        assert_eq!(state.request_resolution().matched.len(), 1);
        assert_eq!(state.request_resolution().ambiguous.len(), 1);
        assert_eq!(state.request_resolution().blocked_secrets.len(), 1);
        assert_eq!(state.request_resolution().blocked_sandbox.len(), 1);

        state.toggle_request_ambiguous_choice("mod.rs", "src/a/mod.rs");
        assert_eq!(state.request_effective_target_count(), 2);

        state.set_request_strategy(RequestSelectionStrategy::ReplaceSelection);
        let applied = state.apply_context_request(true);
        assert_eq!(applied, 2);
        assert!(!state.is_request_modal_open());
        assert_eq!(state.pack_content_mode(), PackContentMode::Full);

        let copied = container.clipboard().read_text().unwrap();
        assert!(copied.contains("fn main() {}"));
        assert!(copied.contains("pub fn alpha() {}"));
        assert!(!copied.contains("pub fn beta() {}"));
        assert!(!copied.contains("API_KEY=secret"));
    }

    #[test]
    fn opening_projects_records_and_persists_recent_projects_history() {
        let temp = TempDir::new().unwrap();
        let cfg_path = temp.path().join("global/config.json");
        let repo_a = temp.path().join("repo_a");
        let repo_b = temp.path().join("repo_b");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();
        fs::write(repo_a.join("a.rs"), "pub fn a() {}\n").unwrap();
        fs::write(repo_b.join("b.rs"), "pub fn b() {}\n").unwrap();

        let container = AppContainer::for_testing(cfg_path);
        let mut state = ContextPackerState::new(container.clone(), Some(repo_a));
        state.open_project(repo_b).unwrap();

        let persisted = container.preset_service().load_global_config();
        assert_eq!(persisted.recent_projects.len(), 2);
        assert!(persisted.recent_projects[0].ends_with("repo_b"));
        assert!(persisted.recent_projects[1].ends_with("repo_a"));
    }

    #[test]
    fn auto_dependency_expansion_pulls_dependencies_and_supports_signatures_only_mode() {
        let temp = TempDir::new().unwrap();
        let cfg_path = temp.path().join("global/config.json");
        let root = temp.path().join("repo");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/a.ts"),
            "import { helper } from './d';\nexport function runA() { return helper() + 1; }\n",
        )
        .unwrap();
        fs::write(
            root.join("src/d.ts"),
            "export function helper() {\n    const secretStep = 999;\n    return secretStep;\n}\n",
        )
        .unwrap();
        fs::write(root.join("src/unrelated.ts"), "export const other = 0;\n").unwrap();

        let container = AppContainer::for_testing(cfg_path);
        let mut state = ContextPackerState::new(container, Some(root));
        state.set_directory_selected("", false);
        state.set_file_selected("src/a.ts", true);
        assert_eq!(state.tree_projection().selected_files(), 1);

        state.toggle_dependency_expansion();
        assert_eq!(state.auto_dependency_count(), 1);
        assert_eq!(state.tree_projection().selected_files(), 2);
        assert!(state.preview_buffer().as_str().contains("secretStep = 999"));
        assert!(!state.preview_buffer().as_str().contains("unrelated.ts"));

        state.apply_dependency_config_action(
            crate::features::context_packer::components::rules_editor::DependencyConfigAction::SetRenderMode(
                core::preset::models::preset::DependencyRenderMode::SignaturesOnly,
            ),
        );
        let mixed_preview = state.preview_buffer().as_str();
        assert!(mixed_preview.contains("return helper() + 1;"));
        assert!(mixed_preview.contains("export function helper() { /* ... */ }"));
        assert!(!mixed_preview.contains("secretStep = 999"));

        state.set_file_selected("src/a.ts", false);
        assert_eq!(state.auto_dependency_count(), 0);
        assert_eq!(state.tree_projection().selected_files(), 0);
    }
}
