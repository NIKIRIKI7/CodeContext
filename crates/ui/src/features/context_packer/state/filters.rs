use std::collections::BTreeMap;

use core::shared_kernel::fs::file_kind::split_file_name_and_ext;
use di::AppContainer;

use crate::features::context_packer::components::file_tree::{
    QuickFilterChip, QuickFilterChipKind,
};
use crate::features::context_packer::components::filter_modal::{
    ExtensionFilterMode, ExtensionStatItem, FilterModalProps, FolderRuleItem, RegexTargetScope,
    RegexTemplateItem,
};
use crate::locale::UiLabels;
use crate::theme::ThemeTokens;

use super::{ContextPackerState, ModalInputFocus};

impl ContextPackerState {
    #[inline]
    pub const fn toggle_filters_popover(&mut self) {
        self.ui_status.filters_popover_open = !self.ui_status.filters_popover_open;
    }

    #[inline]
    pub const fn toggle_regex_filter_panel(&mut self) {
        self.ui_status.regex_filter_open = !self.ui_status.regex_filter_open;
        if self.ui_status.regex_filter_open {
            self.prompt_modal_open = false;
            self.request_modal_open = false;
        } else {
            self.modal_input_focus = ModalInputFocus::None;
        }
    }

    #[inline]
    pub const fn set_regex_filter_open(&mut self, open: bool) {
        self.ui_status.regex_filter_open = open;
        if open {
            self.prompt_modal_open = false;
            self.request_modal_open = false;
        } else {
            self.modal_input_focus = ModalInputFocus::None;
        }
    }

    #[inline]
    pub const fn set_regex_input_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::RegexPattern } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_regex_input_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::RegexPattern)
    }

    #[inline]
    pub const fn set_regex_name_input_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::RegexTemplateName } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_regex_name_input_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::RegexTemplateName)
    }

    pub fn append_regex_name_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::RegexTemplateName;
        self.regex_name_draft.push(ch);
    }

    pub fn pop_regex_name_char(&mut self) -> bool {
        self.regex_name_draft.pop().is_some()
    }

    pub fn submit_manual_regex_template(&mut self) -> bool {
        let pattern = self.regex_draft.trim().to_owned();
        if pattern.is_empty() || !self.regex_is_valid {
            return false;
        }
        let raw_name = std::mem::take(&mut self.regex_name_draft);
        let name_trimmed = raw_name.trim();
        let display_name =
            if name_trimmed.is_empty() { pattern.clone() } else { name_trimmed.to_owned() };

        let templates = &mut self.resolved_config.effective_preset.filters.regex_templates;
        if let Some(existing) =
            templates.iter_mut().find(|t| t.pattern == pattern && t.scope == self.regex_scope)
        {
            existing.name.clone_from(&display_name);
            existing.name_en = display_name;
        } else {
            let next_id = format!("custom_re_{}", templates.len() + 1);
            templates.push(RegexTemplateItem {
                id: next_id,
                name: display_name.clone(),
                name_en: display_name,
                pattern,
                scope: self.regex_scope,
                is_custom: true,
            });
        }
        self.modal_input_focus = ModalInputFocus::None;
        let _ = self.save_current_preset_globally();
        true
    }

    pub fn apply_regex_template_by_index(&mut self, index: usize) {
        let Some(tpl) =
            self.resolved_config.effective_preset.filters.regex_templates.get(index).cloned()
        else {
            return;
        };
        if self.regex_draft == tpl.pattern && self.regex_scope == tpl.scope {
            self.regex_draft.clear();
        } else {
            self.regex_scope = tpl.scope;
            self.regex_draft = tpl.pattern;
        }
        self.apply_regex_draft_to_preset();
    }

    pub fn delete_regex_template(&mut self, index: usize) -> bool {
        let templates = &mut self.resolved_config.effective_preset.filters.regex_templates;
        if index >= templates.len() {
            return false;
        }
        let removed = templates.remove(index);
        if self.regex_draft == removed.pattern && self.regex_scope == removed.scope {
            self.regex_draft.clear();
            self.apply_regex_draft_to_preset();
        }
        let _ = self.save_current_preset_globally();
        true
    }

    #[inline]
    pub const fn set_folder_input_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::FolderName } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_folder_input_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::FolderName)
    }

    pub fn append_folder_input_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::FolderName;
        self.folder_input_draft.push(ch);
    }

    pub fn pop_folder_input_char(&mut self) -> bool {
        self.folder_input_draft.pop().is_some()
    }

    #[inline]
    pub const fn set_extension_input_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::CustomExtension } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_extension_input_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::CustomExtension)
    }

    pub fn append_extension_input_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::CustomExtension;
        self.extension_input_draft.push(ch);
    }

    pub fn pop_extension_input_char(&mut self) -> bool {
        self.extension_input_draft.pop().is_some()
    }

    pub fn submit_manual_extension(&mut self) {
        let raw = std::mem::take(&mut self.extension_input_draft);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }

        for part in trimmed.split([',', ';', ' ']) {
            let clean = part.trim().trim_start_matches('.').to_ascii_lowercase();
            if clean.is_empty() {
                continue;
            }
            self.discovered_ext_counts.entry(clean.clone()).or_insert(0);

            if self.ext_filter_mode == ExtensionFilterMode::All {
                self.ext_filter_mode = ExtensionFilterMode::IncludeOnly;
            }

            let filters = &mut self.resolved_config.effective_preset.filters;
            match self.ext_filter_mode {
                ExtensionFilterMode::ExcludeSelected => {
                    if !filters.exclude_extensions.iter().any(|e| e.eq_ignore_ascii_case(&clean)) {
                        filters.exclude_extensions.push(clean);
                    }
                }
                ExtensionFilterMode::All | ExtensionFilterMode::IncludeOnly => {
                    if !filters.include_extensions.iter().any(|e| e.eq_ignore_ascii_case(&clean)) {
                        filters.include_extensions.push(clean);
                    }
                }
            }
        }
        let _ = self.rescan_current_project();
    }

    pub fn submit_manual_folder_exclusion(&mut self) {
        let clean = self.folder_input_draft.trim().trim_matches(['/', '\\']).to_owned();
        self.folder_input_draft.clear();
        if clean.is_empty() || clean == ".git" || clean == ".ctxpack" {
            return;
        }
        if clean.contains('/') || clean.contains('*') {
            let globs = &mut self.resolved_config.effective_preset.folder_filters.exclude_globs;
            if !globs.iter().any(|g| g == &clean) {
                globs.push(clean);
            }
        } else {
            let names = &mut self.resolved_config.effective_preset.folder_filters.exclude_names;
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&clean)) {
                names.push(clean);
            }
        }
        let _ = self.rescan_current_project();
    }

    pub fn set_extension_filter_mode(&mut self, mode: ExtensionFilterMode) {
        if self.ext_filter_mode == mode {
            return;
        }
        let filters = &mut self.resolved_config.effective_preset.filters;
        match mode {
            ExtensionFilterMode::All => {
                filters.include_extensions.clear();
                filters.exclude_extensions.clear();
            }
            ExtensionFilterMode::IncludeOnly => {
                if filters.include_extensions.is_empty() && !filters.exclude_extensions.is_empty() {
                    filters.include_extensions = std::mem::take(&mut filters.exclude_extensions);
                } else {
                    filters.exclude_extensions.clear();
                }
            }
            ExtensionFilterMode::ExcludeSelected => {
                if filters.exclude_extensions.is_empty() && !filters.include_extensions.is_empty() {
                    filters.exclude_extensions = std::mem::take(&mut filters.include_extensions);
                } else {
                    filters.include_extensions.clear();
                }
            }
        }
        self.ext_filter_mode = mode;
        let _ = self.rescan_current_project();
    }

    pub fn toggle_extension_in_modal(&mut self, ext: &str) {
        let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        if self.ext_filter_mode == ExtensionFilterMode::All {
            self.ext_filter_mode = ExtensionFilterMode::IncludeOnly;
        }
        let filters = &mut self.resolved_config.effective_preset.filters;
        let target_vec = match self.ext_filter_mode {
            ExtensionFilterMode::ExcludeSelected => &mut filters.exclude_extensions,
            ExtensionFilterMode::All | ExtensionFilterMode::IncludeOnly => {
                &mut filters.include_extensions
            }
        };
        if let Some(pos) = target_vec.iter().position(|e| e.eq_ignore_ascii_case(&clean)) {
            target_vec.remove(pos);
        } else {
            target_vec.push(clean);
        }
        if filters.include_extensions.is_empty() && filters.exclude_extensions.is_empty() {
            self.ext_filter_mode = ExtensionFilterMode::All;
        }
        let _ = self.rescan_current_project();
    }

    pub fn select_regex_scope(&mut self, scope: RegexTargetScope) {
        self.regex_scope = scope;
        self.apply_regex_draft_to_preset();
    }

    pub fn toggle_regex_case_sensitive(&mut self) {
        let preset = &mut self.resolved_config.effective_preset;
        match self.regex_scope {
            RegexTargetScope::FilesExclude | RegexTargetScope::FilesInclude => {
                preset.filters.regex_case_sensitive = !preset.filters.regex_case_sensitive;
            }
            RegexTargetScope::FoldersExclude | RegexTargetScope::FoldersInclude => {
                preset.folder_filters.regex_case_sensitive =
                    !preset.folder_filters.regex_case_sensitive;
            }
        }
        let _ = self.rescan_current_project();
    }

    pub fn append_regex_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::RegexPattern;
        self.regex_draft.push(ch);
        self.apply_regex_draft_to_preset();
    }

    pub fn pop_regex_char(&mut self) -> bool {
        if self.regex_draft.pop().is_some() {
            self.apply_regex_draft_to_preset();
            return true;
        }
        false
    }

    pub fn clear_regex_draft(&mut self) {
        if !self.regex_draft.is_empty() {
            self.regex_draft.clear();
            self.apply_regex_draft_to_preset();
        }
    }

    pub fn apply_regex_preset_pattern(&mut self, pattern: &str) {
        if self.regex_draft == pattern {
            self.regex_draft.clear();
        } else {
            pattern.clone_into(&mut self.regex_draft);
        }
        self.apply_regex_draft_to_preset();
    }

    pub fn reset_all_filters(&mut self) {
        let saved_templates =
            std::mem::take(&mut self.resolved_config.effective_preset.filters.regex_templates);
        let preset = &mut self.resolved_config.effective_preset;
        preset.filters = core::preset::models::preset::FileFilters::default();
        if !saved_templates.is_empty() {
            preset.filters.regex_templates = saved_templates;
        }
        preset.folder_filters = core::preset::models::preset::FolderFilters::default();
        self.ext_filter_mode = ExtensionFilterMode::All;
        self.regex_scope = RegexTargetScope::FilesExclude;
        self.regex_draft.clear();
        self.regex_name_draft.clear();
        self.regex_is_valid = true;
        let _ = self.rescan_current_project();
    }

    pub fn active_custom_filter_rules_count(&self) -> usize {
        let preset = &self.resolved_config.effective_preset;
        let ext_rules =
            preset.filters.include_extensions.len() + preset.filters.exclude_extensions.len();
        let regex_rules = usize::from(preset.filters.include_regex.is_some())
            + usize::from(preset.filters.exclude_regex.is_some())
            + usize::from(preset.folder_filters.include_regex_folders.is_some())
            + usize::from(preset.folder_filters.exclude_regex_folders.is_some());
        let folder_rules = preset.folder_filters.only_folders.len()
            + preset.folder_filters.exclude_globs.len()
            + preset.folder_filters.folder_overrides.len();
        ext_rules + regex_rules + folder_rules
    }

    pub fn build_filter_modal_props(
        &self,
        labels: &'static UiLabels,
        theme: &'static ThemeTokens,
    ) -> FilterModalProps {
        let preset = &self.resolved_config.effective_preset;
        let mut ext_map = self.discovered_ext_counts.clone();
        for ext in
            preset.filters.include_extensions.iter().chain(&preset.filters.exclude_extensions)
        {
            ext_map.entry(ext.clone()).or_insert(0);
        }
        let mut sorted_exts: Vec<(String, usize)> = ext_map.into_iter().collect();
        sorted_exts.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let extensions = sorted_exts
            .into_iter()
            .map(|(ext, count)| {
                let selected = match self.ext_filter_mode {
                    ExtensionFilterMode::All => false,
                    ExtensionFilterMode::IncludeOnly => preset
                        .filters
                        .include_extensions
                        .iter()
                        .any(|e| e.eq_ignore_ascii_case(&ext)),
                    ExtensionFilterMode::ExcludeSelected => preset
                        .filters
                        .exclude_extensions
                        .iter()
                        .any(|e| e.eq_ignore_ascii_case(&ext)),
                };
                ExtensionStatItem { ext, count, selected }
            })
            .collect();

        let mut all_folder_names: Vec<String> = vec![
            "target".to_owned(),
            "node_modules".to_owned(),
            "dist".to_owned(),
            "build".to_owned(),
            "tests".to_owned(),
            "benches".to_owned(),
            "docs".to_owned(),
            "assets".to_owned(),
            ".venv".to_owned(),
            "vendor".to_owned(),
        ];
        for top_dir in &self.discovered_top_folders {
            if top_dir != ".git"
                && top_dir != ".ctxpack"
                && !all_folder_names.iter().any(|n| n.eq_ignore_ascii_case(top_dir))
            {
                all_folder_names.push(top_dir.clone());
            }
        }
        for exc_name in &preset.folder_filters.exclude_names {
            if exc_name != ".git"
                && exc_name != ".ctxpack"
                && !all_folder_names.iter().any(|n| n.eq_ignore_ascii_case(exc_name))
            {
                all_folder_names.push(exc_name.clone());
            }
        }
        for exc_glob in &preset.folder_filters.exclude_globs {
            if !all_folder_names.iter().any(|n| n == exc_glob) {
                all_folder_names.push(exc_glob.clone());
            }
        }

        let folders = all_folder_names
            .into_iter()
            .map(|name| {
                let is_excluded = preset
                    .folder_filters
                    .exclude_names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&name))
                    || preset.folder_filters.exclude_globs.iter().any(|g| g == &name);
                FolderRuleItem { name, is_excluded, is_project_folder: true }
            })
            .collect();

        let regex_case_sensitive = match self.regex_scope {
            RegexTargetScope::FilesExclude | RegexTargetScope::FilesInclude => {
                preset.filters.regex_case_sensitive
            }
            RegexTargetScope::FoldersExclude | RegexTargetScope::FoldersInclude => {
                preset.folder_filters.regex_case_sensitive
            }
        };

        FilterModalProps {
            ext_mode: self.ext_filter_mode,
            extensions,
            extension_input_draft: self.extension_input_draft.clone(),
            extension_input_focused: self.is_extension_input_focused(),
            folders,
            folder_input_draft: self.folder_input_draft.clone(),
            folder_input_focused: self.is_folder_input_focused(),
            regex_scope: self.regex_scope,
            regex_pattern: self.regex_draft.clone(),
            regex_focused: self.is_regex_input_focused(),
            regex_name_draft: self.regex_name_draft.clone(),
            regex_name_focused: self.is_regex_name_input_focused(),
            regex_case_sensitive,
            regex_is_valid: self.regex_is_valid,
            regex_templates: preset.filters.regex_templates.clone(),
            active_rules_count: self.active_custom_filter_rules_count(),
            selected_files_count: self.tree_projection.selected_files(),
            total_files_count: self.tree_projection.total_indexed_files(),
            labels,
            theme,
        }
    }

    pub(super) fn sync_filter_controls_from_preset(&mut self) {
        let preset = &self.resolved_config.effective_preset;
        self.ext_filter_mode = if !preset.filters.include_extensions.is_empty() {
            ExtensionFilterMode::IncludeOnly
        } else if !preset.filters.exclude_extensions.is_empty() {
            ExtensionFilterMode::ExcludeSelected
        } else {
            ExtensionFilterMode::All
        };

        if let Some(ref pat) = preset.filters.exclude_regex {
            self.regex_scope = RegexTargetScope::FilesExclude;
            self.regex_draft.clone_from(pat);
        } else if let Some(ref pat) = preset.filters.include_regex {
            self.regex_scope = RegexTargetScope::FilesInclude;
            self.regex_draft.clone_from(pat);
        } else if let Some(ref pat) = preset.folder_filters.exclude_regex_folders {
            self.regex_scope = RegexTargetScope::FoldersExclude;
            self.regex_draft.clone_from(pat);
        } else if let Some(ref pat) = preset.folder_filters.include_regex_folders {
            self.regex_scope = RegexTargetScope::FoldersInclude;
            self.regex_draft.clone_from(pat);
        } else {
            self.regex_draft.clear();
        }
    }

    fn apply_regex_draft_to_preset(&mut self) {
        let preset = &mut self.resolved_config.effective_preset;
        let case_sensitive = match self.regex_scope {
            RegexTargetScope::FilesExclude | RegexTargetScope::FilesInclude => {
                preset.filters.regex_case_sensitive
            }
            RegexTargetScope::FoldersExclude | RegexTargetScope::FoldersInclude => {
                preset.folder_filters.regex_case_sensitive
            }
        };
        let trimmed = self.regex_draft.trim();
        self.regex_is_valid = AppContainer::is_valid_regex(trimmed, case_sensitive);
        if !self.regex_is_valid {
            return;
        }
        preset.filters.include_regex = None;
        preset.filters.exclude_regex = None;
        preset.folder_filters.include_regex_folders = None;
        preset.folder_filters.exclude_regex_folders = None;
        if !trimmed.is_empty() {
            let owned = Some(trimmed.to_owned());
            match self.regex_scope {
                RegexTargetScope::FilesExclude => preset.filters.exclude_regex = owned,
                RegexTargetScope::FilesInclude => preset.filters.include_regex = owned,
                RegexTargetScope::FoldersExclude => {
                    preset.folder_filters.exclude_regex_folders = owned;
                }
                RegexTargetScope::FoldersInclude => {
                    preset.folder_filters.include_regex_folders = owned;
                }
            }
        }
        let _ = self.rescan_current_project();
    }

    pub fn toggle_quick_filter_chip(&mut self, kind: &QuickFilterChipKind) {
        match kind {
            QuickFilterChipKind::Extension(ext) => {
                self.resolved_config.effective_preset.toggle_extension_filter(ext);
            }
            QuickFilterChipKind::ExcludedFolder(folder) => {
                let globs = &mut self.resolved_config.effective_preset.folder_filters.exclude_globs;
                if let Some(pos) = globs.iter().position(|g| g == folder) {
                    globs.remove(pos);
                } else {
                    self.resolved_config.effective_preset.toggle_excluded_folder_name(folder);
                }
            }
        }
        let _ = self.rescan_current_project();
    }

    pub fn build_quick_filter_chips(&self) -> Vec<QuickFilterChip> {
        let mut ext_counts: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(ref proj) = self.project {
            for entry in proj.entries() {
                if let (_, Some(ext)) = split_file_name_and_ext(&entry.rel_path) {
                    let lower = ext.to_ascii_lowercase();
                    *ext_counts.entry(lower).or_insert(0) += 1;
                }
            }
        }
        let preset = &self.resolved_config.effective_preset;
        for active_ext in &preset.filters.include_extensions {
            ext_counts.entry(active_ext.clone()).or_insert(0);
        }

        let mut sorted_exts: Vec<(String, usize)> = ext_counts.into_iter().collect();
        sorted_exts.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut chips = Vec::with_capacity(sorted_exts.len() + 3);
        for (ext, count) in sorted_exts {
            let active =
                preset.filters.include_extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext));
            let label = if count > 0 { format!(".{ext} {count}") } else { format!(".{ext}") };
            chips.push(QuickFilterChip {
                label,
                active,
                kind: QuickFilterChipKind::Extension(ext),
            });
        }

        for folder_name in ["target", "node_modules", "dist"] {
            let is_excluded = preset
                .folder_filters
                .exclude_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(folder_name));
            chips.push(QuickFilterChip {
                label: format!("✕ {folder_name}"),
                active: is_excluded,
                kind: QuickFilterChipKind::ExcludedFolder(folder_name.to_owned()),
            });
        }
        chips
    }
}
