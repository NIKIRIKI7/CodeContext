use core::preset::models::template::{
    PromptBlockItem, PromptCategory, SystemPromptMode, default_prompt_blocks,
};

use crate::features::context_packer::components::filter_modal::SystemPromptModalProps;
use crate::locale::UiLabels;
use crate::theme::ThemeTokens;

use super::{ContextPackerState, ModalInputFocus};

impl ContextPackerState {
    #[inline]
    pub const fn is_prompt_modal_open(&self) -> bool {
        self.prompt_modal_open
    }

    #[inline]
    pub const fn set_prompt_modal_open(&mut self, open: bool) {
        self.prompt_modal_open = open;
        if open {
            self.ui_status.regex_filter_open = false;
            self.request_modal_open = false;
            self.modal_input_focus = ModalInputFocus::None;
        }
    }

    #[inline]
    pub const fn prompt_category_filter(&self) -> Option<PromptCategory> {
        self.prompt_category_filter
    }

    #[inline]
    pub const fn set_prompt_category_filter(&mut self, category: Option<PromptCategory>) {
        self.prompt_category_filter = category;
        if let Some(cat) = category {
            self.new_prompt_category = cat;
        }
    }

    #[inline]
    pub const fn new_prompt_category(&self) -> PromptCategory {
        self.new_prompt_category
    }

    #[inline]
    pub const fn set_new_prompt_category(&mut self, category: PromptCategory) {
        self.new_prompt_category = category;
    }

    pub fn select_system_prompt_mode(&mut self, mode: SystemPromptMode) {
        self.ui_status.copied_recently = false;
        let tpl = &mut self.resolved_config.effective_preset.template;
        for b in &mut tpl.prompt_blocks {
            b.enabled = false;
        }
        match mode {
            SystemPromptMode::None => {
                tpl.preamble.clear();
                tpl.system_prompt_preset = SystemPromptMode::None;
            }
            SystemPromptMode::SearchReplacePatch => {
                if let Some(b) = tpl.prompt_blocks.iter_mut().find(|b| b.id == "tech_patcher_full")
                {
                    b.enabled = true;
                }
                tpl.sync_preamble_from_blocks();
                tpl.system_prompt_preset = SystemPromptMode::SearchReplacePatch;
            }
            SystemPromptMode::CanonicalFullFiles => {
                if let Some(b) =
                    tpl.prompt_blocks.iter_mut().find(|b| b.id == "tech_canonical_full")
                {
                    b.enabled = true;
                }
                tpl.sync_preamble_from_blocks();
                tpl.system_prompt_preset = SystemPromptMode::CanonicalFullFiles;
            }
            SystemPromptMode::UnifiedDiffPatch => {
                if let Some(b) = tpl.prompt_blocks.iter_mut().find(|b| b.id == "tech_unified_diff")
                {
                    b.enabled = true;
                }
                tpl.sync_preamble_from_blocks();
                tpl.system_prompt_preset = SystemPromptMode::UnifiedDiffPatch;
            }
            SystemPromptMode::Custom => {
                tpl.system_prompt_preset = SystemPromptMode::Custom;
            }
        }
        self.repack_from_memory_cache();
    }

    pub fn toggle_prompt_block(&mut self, index: usize) {
        let tpl = &mut self.resolved_config.effective_preset.template;
        if let Some(block) = tpl.prompt_blocks.get_mut(index) {
            block.enabled = !block.enabled;
            tpl.sync_preamble_from_blocks();
            self.ui_status.copied_recently = false;
            self.repack_from_memory_cache();
        }
    }

    pub fn move_prompt_block_up(&mut self, index: usize) {
        let tpl = &mut self.resolved_config.effective_preset.template;
        if index > 0 && index < tpl.prompt_blocks.len() {
            tpl.prompt_blocks.swap(index - 1, index);
            tpl.sync_preamble_from_blocks();
            self.ui_status.copied_recently = false;
            self.repack_from_memory_cache();
        }
    }

    pub fn move_prompt_block_down(&mut self, index: usize) {
        let tpl = &mut self.resolved_config.effective_preset.template;
        if index + 1 < tpl.prompt_blocks.len() {
            tpl.prompt_blocks.swap(index, index + 1);
            tpl.sync_preamble_from_blocks();
            self.ui_status.copied_recently = false;
            self.repack_from_memory_cache();
        }
    }

    pub fn add_custom_prompt_block(&mut self, category: PromptCategory, text: &str) {
        self.add_custom_prompt_block_with_title(category, "", text);
    }

    pub fn add_custom_prompt_block_with_title(
        &mut self,
        category: PromptCategory,
        custom_title: &str,
        text: &str,
    ) {
        self.add_custom_prompt_block_full(category, None, custom_title, text);
    }

    pub fn add_custom_prompt_block_full(
        &mut self,
        category: PromptCategory,
        custom_category: Option<String>,
        custom_title: &str,
        text: &str,
    ) {
        let trimmed_content = text.trim();
        let trimmed_title = custom_title.trim();
        if trimmed_content.is_empty() && trimmed_title.is_empty() {
            return;
        }
        let effective_content =
            if trimmed_content.is_empty() { trimmed_title } else { trimmed_content };

        let tpl = &mut self.resolved_config.effective_preset.template;
        let cat_count = tpl.prompt_blocks.iter().filter(|b| b.category == category).count() + 1;
        let short_title = if trimmed_title.is_empty() {
            let first_line = effective_content.lines().next().unwrap_or("Custom").trim();
            if first_line.chars().count() > 48 {
                let prefix: String = first_line.chars().take(48).collect();
                format!("{prefix}…")
            } else {
                first_line.to_owned()
            }
        } else {
            trimmed_title.to_owned()
        };

        let cat_tag = match category {
            PromptCategory::Patcher => "patcher",
            PromptCategory::Architecture => "arch",
            PromptCategory::Behavior => "behavior",
            PromptCategory::Custom => "custom",
        };
        let unique_id = format!("custom_{cat_tag}_{cat_count}");

        tpl.prompt_blocks.push(PromptBlockItem {
            id: unique_id,
            title: short_title,
            category,
            custom_category: custom_category.filter(|s| !s.trim().is_empty()),
            content: effective_content.to_owned(),
            enabled: true,
        });

        tpl.sync_preamble_from_blocks();
        self.ui_status.copied_recently = false;
        self.repack_from_memory_cache();
        let _ = self.save_current_preset_globally();
    }

    pub fn set_custom_system_prompt_text(&mut self, text: &str) {
        self.add_custom_prompt_block(self.new_prompt_category, text);
    }

    pub fn paste_into_prompt_composer(&mut self, clipboard_text: &str) {
        let trimmed = clipboard_text.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.is_prompt_category_focused() {
            let first_line = trimmed.lines().next().unwrap_or(trimmed).trim();
            self.prompt_category_draft.push_str(first_line);
            return;
        }
        if self.is_prompt_title_focused() {
            let first_line = trimmed.lines().next().unwrap_or(trimmed).trim();
            self.prompt_title_draft.push_str(first_line);
            return;
        }
        if self.prompt_title_draft.trim().is_empty() {
            let first_line = trimmed.lines().next().unwrap_or(trimmed).trim();
            if first_line.chars().count() > 48 {
                let prefix: String = first_line.chars().take(48).collect();
                self.prompt_title_draft = format!("{prefix}…");
            } else {
                first_line.clone_into(&mut self.prompt_title_draft);
            }
        }
        if !self.prompt_input_draft.is_empty() && !self.prompt_input_draft.ends_with('\n') {
            self.prompt_input_draft.push('\n');
        }
        self.prompt_input_draft.push_str(trimmed);
        self.modal_input_focus = ModalInputFocus::PromptDraft;
    }

    pub fn delete_prompt_block(&mut self, index: usize) {
        let tpl = &mut self.resolved_config.effective_preset.template;
        if index < tpl.prompt_blocks.len() {
            tpl.prompt_blocks.remove(index);
            tpl.sync_preamble_from_blocks();
            self.ui_status.copied_recently = false;
            self.repack_from_memory_cache();
            let _ = self.save_current_preset_globally();
        }
    }

    #[inline]
    pub const fn set_prompt_category_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::PromptCategory } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_prompt_category_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::PromptCategory)
    }

    pub fn append_prompt_category_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::PromptCategory;
        self.prompt_category_draft.push(ch);
    }

    pub fn pop_prompt_category_char(&mut self) -> bool {
        self.prompt_category_draft.pop().is_some()
    }

    #[inline]
    pub const fn set_prompt_title_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::PromptTitle } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_prompt_title_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::PromptTitle)
    }

    pub fn append_prompt_title_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::PromptTitle;
        self.prompt_title_draft.push(ch);
    }

    pub fn pop_prompt_title_char(&mut self) -> bool {
        self.prompt_title_draft.pop().is_some()
    }

    #[inline]
    pub const fn set_prompt_input_focused(&mut self, focused: bool) {
        self.modal_input_focus =
            if focused { ModalInputFocus::PromptDraft } else { ModalInputFocus::None };
    }

    #[inline]
    pub const fn is_prompt_input_focused(&self) -> bool {
        matches!(self.modal_input_focus, ModalInputFocus::PromptDraft)
    }

    pub fn append_prompt_input_char(&mut self, ch: char) {
        self.modal_input_focus = ModalInputFocus::PromptDraft;
        self.prompt_input_draft.push(ch);
    }

    pub fn pop_prompt_input_char(&mut self) -> bool {
        self.prompt_input_draft.pop().is_some()
    }

    pub fn submit_manual_prompt_draft(&mut self) {
        let cat_draft = std::mem::take(&mut self.prompt_category_draft);
        let title_draft = std::mem::take(&mut self.prompt_title_draft);
        let content_draft = std::mem::take(&mut self.prompt_input_draft);
        if title_draft.trim().is_empty() && content_draft.trim().is_empty() {
            return;
        }
        let (category, custom_cat) =
            resolve_category_from_text(&cat_draft, self.new_prompt_category);
        self.add_custom_prompt_block_full(category, custom_cat, &title_draft, &content_draft);
    }

    pub fn reset_system_prompt_to_builtin(&mut self) {
        self.ui_status.copied_recently = false;
        let tpl = &mut self.resolved_config.effective_preset.template;
        tpl.prompt_blocks = default_prompt_blocks();
        tpl.preamble.clear();
        tpl.system_prompt_preset = SystemPromptMode::None;
        self.repack_from_memory_cache();
        let _ = self.save_current_preset_globally();
    }

    pub fn build_system_prompt_modal_props(
        &self,
        labels: &'static UiLabels,
        theme: &'static ThemeTokens,
    ) -> SystemPromptModalProps {
        let tpl = &self.resolved_config.effective_preset.template;
        SystemPromptModalProps {
            active_category: self.prompt_category_filter,
            prompt_category_draft: self.prompt_category_draft.clone(),
            prompt_category_focused: self.is_prompt_category_focused(),
            prompt_title_draft: self.prompt_title_draft.clone(),
            prompt_title_focused: self.is_prompt_title_focused(),
            prompt_input_draft: self.prompt_input_draft.clone(),
            prompt_input_focused: self.is_prompt_input_focused(),
            blocks: tpl.prompt_blocks.clone(),
            effective_prompt_text: tpl.effective_preamble().to_owned(),
            labels,
            theme,
        }
    }
}

fn resolve_category_from_text(
    raw: &str,
    fallback: PromptCategory,
) -> (PromptCategory, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (fallback, None);
    }
    let lower = trimmed.to_lowercase();
    match lower.as_str() {
        "патчер" | "patcher" | "patch" => (PromptCategory::Patcher, None),
        "архитектура" | "architecture" | "arch" => (PromptCategory::Architecture, None),
        "поведение ии" | "поведение" | "behavior" | "ai behavior" => {
            (PromptCategory::Behavior, None)
        }
        "свои" | "custom" => (PromptCategory::Custom, None),
        _ => (PromptCategory::Custom, Some(trimmed.to_owned())),
    }
}
