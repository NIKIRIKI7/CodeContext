use core::shared_kernel::execution::cancel_token::CancelToken;
use di::AppContainer;

use crate::features::context_packer::components::file_tree::{
    CreateEntryKind, CreatingEntryState, TreeContextMenuState, TreeSortMode,
};
use crate::shared::containers::virtual_text::VirtualTextBuffer;

use super::ContextPackerState;

impl ContextPackerState {
    #[inline]
    pub const fn tree_context_menu(&self) -> Option<&TreeContextMenuState> {
        self.tree_context_menu.as_ref()
    }

    pub fn open_tree_context_menu(&mut self, path: &str, is_dir: bool, x: f32, y: f32) {
        if !path.is_empty()
            && let Some(idx) = self
                .tree_projection
                .visible_nodes()
                .iter()
                .position(|n| n.path == path && n.is_dir() == is_dir)
        {
            self.focused_tree_index = Some(idx);
        }
        self.tree_context_menu =
            Some(TreeContextMenuState { target_path: path.to_owned(), is_dir, x, y });
    }

    pub fn close_tree_context_menu(&mut self) {
        self.tree_context_menu = None;
    }

    #[inline]
    pub const fn creating_entry(&self) -> Option<&CreatingEntryState> {
        self.creating_entry.as_ref()
    }

    pub fn start_creating_entry(&mut self, parent_hint: &str, kind: CreateEntryKind) {
        self.tree_context_menu = None;
        let resolved_parent = if !parent_hint.is_empty() {
            parent_hint.to_owned()
        } else if let Some(idx) = self.focused_tree_index
            && let Some(node) = self.tree_projection.visible_nodes().get(idx)
        {
            if node.is_dir() {
                node.path.clone()
            } else {
                node.path.rsplit_once('/').map_or_else(String::new, |(p, _)| p.to_owned())
            }
        } else {
            String::new()
        };
        if !resolved_parent.is_empty() {
            self.collapsed_dirs.remove(&resolved_parent);
        }
        self.renaming_path = None;
        self.editing_preview_line = None;
        self.creating_entry = Some(CreatingEntryState {
            parent_dir: resolved_parent,
            kind,
            draft_name: String::new(),
        });
    }

    pub fn cancel_creating_entry(&mut self) {
        self.creating_entry = None;
    }

    pub fn append_creating_char(&mut self, ch: char) {
        if let Some(ref mut c) = self.creating_entry {
            c.draft_name.push(ch);
        }
    }

    pub fn pop_creating_char(&mut self) -> bool {
        if let Some(ref mut c) = self.creating_entry {
            return c.draft_name.pop().is_some();
        }
        false
    }

    pub fn commit_creating_entry_on_disk(&mut self) -> Result<String, String> {
        let Some(creating) = self.creating_entry.take() else {
            return Ok(String::new());
        };
        let clean_name = creating.draft_name.trim().trim_matches(['/', '\\']);
        if clean_name.is_empty() {
            return Ok(String::new());
        }
        let rel_path = if creating.parent_dir.is_empty() {
            clean_name.to_owned()
        } else {
            format!("{}/{clean_name}", creating.parent_dir)
        };
        let Some(ref root) = self.project_root.clone() else {
            return Err("No project root".to_owned());
        };
        match creating.kind {
            CreateEntryKind::File => {
                AppContainer::create_project_file(root, &rel_path)?;
            }
            CreateEntryKind::Folder => {
                AppContainer::create_project_folder(root, &rel_path)?;
                self.user_created_dirs.insert(rel_path.clone());
            }
        }
        let _ = self.rescan_current_project();
        if let Some(idx) =
            self.tree_projection.visible_nodes().iter().position(|n| n.path == rel_path)
        {
            self.focused_tree_index = Some(idx);
        }
        Ok(rel_path)
    }

    #[inline]
    pub fn renaming_path(&self) -> Option<&(String, String)> {
        self.renaming_path.as_ref()
    }

    pub fn start_renaming_path(&mut self, rel_path: &str) {
        self.tree_context_menu = None;
        self.creating_entry = None;
        let local_name = rel_path.rsplit_once('/').map_or(rel_path, |(_, name)| name);
        self.renaming_path = Some((rel_path.to_owned(), local_name.to_owned()));
        self.editing_preview_line = None;
    }

    pub fn start_renaming_focused_tree_node(&mut self) -> bool {
        let Some(idx) = self.focused_tree_index else {
            return false;
        };
        let Some(node) = self.tree_projection.visible_nodes().get(idx) else {
            return false;
        };
        let target_path = node.path.clone();
        self.start_renaming_path(&target_path);
        true
    }

    pub fn delete_focused_tree_node(&mut self) -> bool {
        let Some(idx) = self.focused_tree_index else {
            return false;
        };
        let Some(node) = self.tree_projection.visible_nodes().get(idx) else {
            return false;
        };
        let target_path = node.path.clone();
        self.delete_path_on_disk(&target_path).is_ok()
    }

    pub fn cancel_renaming_path(&mut self) {
        self.renaming_path = None;
    }

    pub fn append_rename_char(&mut self, ch: char) {
        if let Some((_, ref mut draft)) = self.renaming_path {
            draft.push(ch);
        }
    }

    pub fn pop_rename_char(&mut self) -> bool {
        if let Some((_, ref mut draft)) = self.renaming_path {
            return draft.pop().is_some();
        }
        false
    }

    pub fn commit_rename_on_disk(&mut self) -> Result<(), String> {
        let Some((old_rel, new_draft)) = self.renaming_path.take() else {
            return Ok(());
        };
        let clean_draft = new_draft.trim().trim_matches(['/', '\\']);
        if clean_draft.is_empty() {
            return Ok(());
        }
        let new_rel = if clean_draft.contains('/') {
            clean_draft.to_owned()
        } else if let Some((parent, _)) = old_rel.rsplit_once('/') {
            format!("{parent}/{clean_draft}")
        } else {
            clean_draft.to_owned()
        };
        if new_rel == old_rel {
            return Ok(());
        }
        let Some(ref root) = self.project_root else {
            return Err("No project root".to_owned());
        };
        AppContainer::rename_project_entry(root, &old_rel, &new_rel)?;
        if self.user_created_dirs.remove(&old_rel) {
            self.user_created_dirs.insert(new_rel.clone());
        }
        if self.collapsed_dirs.remove(&old_rel) {
            self.collapsed_dirs.insert(new_rel.clone());
        }
        let _ = self.rescan_current_project();
        if let Some(idx) =
            self.tree_projection.visible_nodes().iter().position(|n| n.path == new_rel)
        {
            self.focused_tree_index = Some(idx);
        }
        Ok(())
    }

    pub fn delete_path_on_disk(&mut self, rel_path: &str) -> Result<(), String> {
        self.tree_context_menu = None;
        let Some(ref root) = self.project_root.clone() else {
            return Err("No project root".to_owned());
        };
        AppContainer::delete_project_entry_with_backup(root, rel_path)?;
        let prefix = format!("{rel_path}/");
        self.user_created_dirs.retain(|d| d != rel_path && !d.starts_with(&prefix));
        self.renaming_path = None;
        let _ = self.rescan_current_project();
        Ok(())
    }

    #[inline]
    pub fn editing_preview_line(&self) -> Option<(usize, &str)> {
        self.editing_preview_line.as_ref().map(|(idx, s)| (*idx, s.as_str()))
    }

    pub fn start_editing_preview_line(&mut self, line_idx: usize) {
        let raw = self.preview_buffer.raw_line(line_idx).to_owned();
        self.editing_preview_line = Some((line_idx, raw));
        self.renaming_path = None;
    }

    pub fn cancel_editing_preview_line(&mut self) {
        self.editing_preview_line = None;
    }

    pub fn append_preview_line_char(&mut self, ch: char) {
        if let Some((_, ref mut draft)) = self.editing_preview_line {
            draft.push(ch);
        }
    }

    pub fn pop_preview_line_char(&mut self) -> bool {
        if let Some((_, ref mut draft)) = self.editing_preview_line {
            return draft.pop().is_some();
        }
        false
    }

    pub fn commit_preview_line_edit(&mut self) {
        let Some((line_idx, new_line)) = self.editing_preview_line.take() else {
            return;
        };
        let mut lines: Vec<&str> = self.preview_buffer.as_str().lines().collect();
        if let Some(slot) = lines.get_mut(line_idx) {
            *slot = &new_line;
            let updated_text = lines.join("\n");
            self.preview_buffer = VirtualTextBuffer::new(updated_text.as_str());
            if let Some(ref mut res) = self.pack_result
                && let Some(chunk) = res.chunks.get_mut(self.active_chunk_index)
            {
                chunk.content = updated_text;
            }
        }
    }

    pub fn move_preview_line_edit(&mut self, delta: isize) {
        let Some((curr_idx, _)) = self.editing_preview_line else {
            return;
        };
        self.commit_preview_line_edit();
        let total = self.preview_buffer.line_count();
        if total == 0 {
            return;
        }
        let next_idx = if delta < 0 {
            curr_idx.saturating_sub(delta.unsigned_abs())
        } else {
            (curr_idx + delta.unsigned_abs()).min(total - 1)
        };
        self.start_editing_preview_line(next_idx);
    }

    #[inline]
    pub const fn focused_tree_index(&self) -> Option<usize> {
        self.focused_tree_index
    }

    #[inline]
    pub const fn sort_mode(&self) -> TreeSortMode {
        self.sort_mode
    }

    #[inline]
    pub fn take_pending_tree_scroll(&self) -> Option<usize> {
        self.pending_tree_scroll.take()
    }

    #[inline]
    pub fn take_pending_preview_scroll(&self) -> Option<usize> {
        self.pending_preview_scroll.take()
    }

    pub fn toggle_tree_sort_mode(&mut self) {
        self.sort_mode = self.sort_mode.toggle();
        self.focused_tree_index = None;
        self.pending_tree_scroll.set(Some(0));
        self.rebuild_tree_projection();
    }

    pub fn click_folder_in_tree(&mut self, dir_path: &str) {
        self.ui_status.search_focused = false;
        self.tree_context_menu = None;
        let now = std::time::Instant::now();
        if let Some((ref prev_path, prev_time)) = self.last_tree_click
            && prev_path == dir_path
            && now.duration_since(prev_time).as_millis() <= 450
        {
            self.last_tree_click = None;
            self.collapsed_dirs.remove(dir_path);
            self.rebuild_tree_projection();
            self.start_renaming_path(dir_path);
            return;
        }
        self.last_tree_click = Some((dir_path.to_owned(), now));
        self.toggle_directory_expanded(dir_path);
    }

    pub fn select_file_in_tree_and_jump(&mut self, row_idx: usize, rel_path: &str) {
        self.ui_status.search_focused = false;
        self.tree_context_menu = None;
        let now = std::time::Instant::now();
        if let Some((ref prev_path, prev_time)) = self.last_tree_click
            && prev_path == rel_path
            && now.duration_since(prev_time).as_millis() <= 450
        {
            self.last_tree_click = None;
            self.focused_tree_index = Some(row_idx);
            self.start_renaming_path(rel_path);
            return;
        }
        self.last_tree_click = Some((rel_path.to_owned(), now));
        self.focused_tree_index = Some(row_idx);
        let _ = self.jump_to_file_in_preview(rel_path);
    }

    pub fn jump_to_file_in_preview(&mut self, rel_path: &str) -> Option<usize> {
        self.ui_status.search_focused = false;
        let prefix = self.resolved_config.effective_preset.template.file_header_prefix.clone();
        let suffix = self.resolved_config.effective_preset.template.file_header_suffix.clone();

        if let Some(line_idx) =
            self.preview_buffer.find_file_header_line(rel_path, &prefix, &suffix)
        {
            self.pending_preview_scroll.set(Some(line_idx));
            return Some(line_idx);
        }

        if let Some(ref pack_res) = self.pack_result
            && pack_res.chunks.len() > 1
        {
            let target_chunk = pack_res.chunks.iter().enumerate().find_map(|(c_idx, chunk)| {
                if c_idx == self.active_chunk_index {
                    return None;
                }
                let buf = VirtualTextBuffer::new(chunk.content.as_str());
                buf.find_file_header_line(rel_path, &prefix, &suffix).map(|line| (c_idx, buf, line))
            });
            if let Some((c_idx, buf, line_idx)) = target_chunk {
                self.active_chunk_index = c_idx;
                self.ui_status.copied_recently = false;
                self.preview_buffer = buf;
                self.pending_preview_scroll.set(Some(line_idx));
                return Some(line_idx);
            }
        }
        None
    }

    pub fn move_tree_focus_down(&mut self) -> bool {
        let len = self.tree_projection.visible_nodes().len();
        if len == 0 {
            return false;
        }
        let next_idx =
            self.focused_tree_index.map_or(0, |curr| curr.saturating_add(1).min(len - 1));
        if self.focused_tree_index == Some(next_idx) {
            return false;
        }
        self.focused_tree_index = Some(next_idx);
        self.pending_tree_scroll.set(Some(next_idx));
        true
    }

    pub fn move_tree_focus_up(&mut self) -> bool {
        let len = self.tree_projection.visible_nodes().len();
        if len == 0 {
            return false;
        }
        let prev_idx = self.focused_tree_index.map_or(0, |curr| curr.saturating_sub(1));
        if self.focused_tree_index == Some(prev_idx) {
            return false;
        }
        self.focused_tree_index = Some(prev_idx);
        self.pending_tree_scroll.set(Some(prev_idx));
        true
    }

    pub fn toggle_focused_tree_node_checkbox(&mut self) -> usize {
        let Some(idx) = self.focused_tree_index else {
            return 0;
        };
        let Some(node) = self.tree_projection.visible_nodes().get(idx) else {
            return 0;
        };
        let path = node.path.clone();
        let is_dir = node.is_dir();
        self.toggle_tree_node_checkbox(&path, is_dir)
    }

    pub fn expand_or_step_into_focused_tree_node(&mut self) -> bool {
        let Some(idx) = self.focused_tree_index else {
            return false;
        };
        let Some(node) = self.tree_projection.visible_nodes().get(idx) else {
            return false;
        };
        if node.is_dir() {
            if !node.is_expanded {
                let dir_path = node.path.clone();
                self.toggle_directory_expanded(&dir_path);
                return true;
            }
            return self.move_tree_focus_down();
        }
        let file_path = node.path.clone();
        self.select_file_in_tree_and_jump(idx, &file_path);
        true
    }

    pub fn collapse_or_step_out_focused_tree_node(&mut self) -> bool {
        let Some(idx) = self.focused_tree_index else {
            return false;
        };
        let Some(node) = self.tree_projection.visible_nodes().get(idx) else {
            return false;
        };
        if node.is_dir() && node.is_expanded {
            let dir_path = node.path.clone();
            self.toggle_directory_expanded(&dir_path);
            return true;
        }
        let Some((parent_dir, _)) = node.path.rsplit_once('/') else {
            return false;
        };
        if let Some(parent_idx) = self
            .tree_projection
            .visible_nodes()
            .iter()
            .position(|n| n.is_dir() && n.path == parent_dir)
        {
            self.focused_tree_index = Some(parent_idx);
            self.pending_tree_scroll.set(Some(parent_idx));
            return true;
        }
        false
    }

    pub fn activate_focused_tree_node(&mut self) -> bool {
        let Some(idx) = self.focused_tree_index else {
            return false;
        };
        let Some(node) = self.tree_projection.visible_nodes().get(idx) else {
            return false;
        };
        if node.is_dir() {
            let dir_path = node.path.clone();
            self.toggle_directory_expanded(&dir_path);
        } else {
            let file_path = node.path.clone();
            self.select_file_in_tree_and_jump(idx, &file_path);
        }
        true
    }

    pub fn toggle_secret_unlock_in_session(&mut self, rel_path: &str) {
        let is_currently_unlocked =
            self.resolved_config.effective_preset.is_secret_explicitly_allowed(rel_path);
        if is_currently_unlocked {
            self.resolved_config
                .effective_preset
                .explicitly_allowed_secrets
                .retain(|p| p != rel_path);
        } else {
            self.resolved_config
                .effective_preset
                .explicitly_allowed_secrets
                .push(rel_path.to_owned());
        }

        if let Some(ref root) = self.project_root.clone() {
            let token = CancelToken::new();
            let preset = self.resolved_config.effective_preset.clone();
            if let Ok(mut indexed) =
                self.container.pack_service().index_project(root, preset, false, &token)
            {
                if !is_currently_unlocked {
                    let _ = indexed.set_file_selected(rel_path, true);
                }
                self.populate_hydrated_cache_from_project(&indexed, &token);
                self.dependency_graph = self
                    .container
                    .pack_service()
                    .build_dependency_graph(&indexed, &self.hydrated_cache);
                self.project = Some(indexed);
                self.sync_dependency_expansion();
                self.rebuild_tree_projection();
                self.repack_from_memory_cache();
            }
        }
    }
}
