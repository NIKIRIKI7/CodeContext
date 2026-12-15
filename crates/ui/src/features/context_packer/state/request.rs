use core::packing::services::intelligence::request_resolver::ContextRequestResolver;
use core::packing::values::context_request::{ContextRequestResolution, RequestSelectionStrategy};
use core::preset::models::template::PackContentMode;

use crate::features::context_packer::components::modals::request_modal::ContextRequestModalProps;
use crate::locale::UiLabels;
use crate::theme::ThemeTokens;

use super::{ContextPackerState, ModalInputFocus};

impl ContextPackerState {
    #[inline]
    pub const fn is_request_modal_open(&self) -> bool {
        self.request_modal_open
    }

    #[inline]
    pub const fn set_request_modal_open(&mut self, open: bool) {
        self.request_modal_open = open;
        if open {
            self.ui_status.regex_filter_open = false;
            self.prompt_modal_open = false;
            self.modal_input_focus = ModalInputFocus::None;
        }
    }

    #[inline]
    pub const fn request_resolution(&self) -> &ContextRequestResolution {
        &self.request_resolution
    }

    #[inline]
    pub const fn set_request_strategy(&mut self, strategy: RequestSelectionStrategy) {
        self.request_strategy = strategy;
    }

    pub fn set_request_raw_input(&mut self, raw: String) {
        self.request_raw_input = raw;
        self.request_ambiguous_choices.clear();
        self.request_resolution =
            self.project.as_ref().map_or_else(ContextRequestResolution::default, |proj| {
                ContextRequestResolver::resolve_for_project(proj, &self.request_raw_input)
            });
    }

    pub fn load_request_from_clipboard(&mut self) {
        if let Ok(clip_text) = self.container.clipboard().read_text()
            && !clip_text.trim().is_empty()
        {
            self.set_request_raw_input(clip_text);
        }
    }

    pub fn clear_request_input(&mut self) {
        self.request_raw_input.clear();
        self.request_resolution = ContextRequestResolution::default();
        self.request_ambiguous_choices.clear();
    }

    pub fn toggle_request_ambiguous_choice(&mut self, raw_query: &str, candidate_path: &str) {
        if self.request_ambiguous_choices.get(raw_query).is_some_and(|c| c == candidate_path) {
            self.request_ambiguous_choices.remove(raw_query);
        } else {
            self.request_ambiguous_choices.insert(raw_query.to_owned(), candidate_path.to_owned());
        }
    }

    #[inline]
    pub fn request_effective_target_count(&self) -> usize {
        let mut unique_extra = 0_usize;
        for chosen in self.request_ambiguous_choices.values() {
            if !self.request_resolution.matched.iter().any(|m| &m.rel_path == chosen) {
                unique_extra += 1;
            }
        }
        self.request_resolution.matched.len() + unique_extra
    }

    pub fn apply_context_request(&mut self, copy_immediately: bool) -> usize {
        let chosen_ambiguous: Vec<String> =
            self.request_ambiguous_choices.values().cloned().collect();
        let selected_count = {
            let Some(ref mut project) = self.project else {
                return 0;
            };
            ContextRequestResolver::apply_resolution_to_project(
                project,
                &self.request_resolution,
                self.request_strategy,
                &chosen_ambiguous,
            )
        };

        if selected_count > 0 {
            if !self
                .resolved_config
                .effective_preset
                .template
                .pack_content_mode
                .needs_file_contents()
            {
                self.resolved_config.effective_preset.template.pack_content_mode =
                    PackContentMode::Full;
            }
            self.ui_status.copied_recently = false;
            self.active_chunk_index = 0;
            self.sync_dependency_expansion();
            self.rebuild_tree_projection();
            self.repack_from_memory_cache();
            if copy_immediately {
                let _ = self.copy_active_chunk_to_clipboard();
            }
            self.request_modal_open = false;
        }

        selected_count
    }

    pub fn build_request_modal_props(
        &self,
        labels: &'static UiLabels,
        theme: &'static ThemeTokens,
    ) -> ContextRequestModalProps {
        ContextRequestModalProps {
            raw_input: self.request_raw_input.clone(),
            resolution: self.request_resolution.clone(),
            strategy: self.request_strategy,
            ambiguous_choices: self.request_ambiguous_choices.clone(),
            effective_target_count: self.request_effective_target_count(),
            labels,
            theme,
        }
    }
}
