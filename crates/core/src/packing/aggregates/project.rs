//! Корень агрегата проекта для упаковки контекста (`Project`).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::packing::aggregates::file_entry::FileEntry;
use crate::preset::models::preset::Preset;
use crate::shared_kernel::execution::anomaly::Anomaly;

/// Происхождение выбора файла в проекте: вручную или автоматически через граф зависимостей.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SelectionOrigin {
    #[default]
    Unselected,
    Manual,
    AutoDependency {
        min_depth: u8,
    },
}

impl SelectionOrigin {
    #[inline]
    pub const fn is_manual(self) -> bool {
        matches!(self, Self::Manual)
    }

    #[inline]
    pub const fn auto_depth(self) -> Option<u8> {
        match self {
            Self::AutoDependency { min_depth } => Some(min_depth),
            Self::Unselected | Self::Manual => None,
        }
    }
}

/// Сравнивает два относительных пути по правилу «папки перед файлами на каждом уровне иерархии»
/// без единой аллокации памяти.
#[inline]
fn compare_entry_with_dir_prefix(entry_path: &str, dir_prefix: &str) -> Ordering {
    let mut rem_e = entry_path;
    let mut rem_p = dir_prefix;
    loop {
        let (seg_p, next_p) = match rem_p.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (rem_p, None),
        };
        let (seg_e, next_e) = match rem_e.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (rem_e, None),
        };
        if next_e.is_none() {
            return Ordering::Greater;
        }
        let cmp = seg_e.cmp(seg_p);
        if cmp != Ordering::Equal {
            return cmp;
        }
        if let Some(np) = next_p {
            rem_p = np;
            rem_e = next_e.unwrap_or("");
        } else {
            return Ordering::Equal;
        }
    }
}

#[inline]
pub fn compare_paths_folders_first(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let mut rem_a = a;
    let mut rem_b = b;
    loop {
        let (seg_a, next_a) = match rem_a.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (rem_a, None),
        };
        let (seg_b, next_b) = match rem_b.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (rem_b, None),
        };

        match (next_a.is_some(), next_b.is_some()) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (true, true) => {
                let cmp = seg_a.cmp(seg_b);
                if cmp != Ordering::Equal {
                    return cmp;
                }
                rem_a = next_a.unwrap_or("");
                rem_b = next_b.unwrap_or("");
            }
            (false, false) => return seg_a.cmp(seg_b),
        }
    }
}

/// Корень агрегата проекта, управляющий деревом файлов и инвариантами их выбора.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    root: PathBuf,
    entries: Vec<FileEntry>,
    selection_origins: Vec<SelectionOrigin>,
    preset: Preset,
    anomalies: Vec<Anomaly>,
    selected_files_count: usize,
    auto_dependency_count: usize,
    selected_bytes: u64,
}

impl Project {
    /// Создаёт агрегат проекта из отсортированного индекса файлов, пресета и списка аномалий.
    pub fn new(
        root: PathBuf,
        mut entries: Vec<FileEntry>,
        preset: Preset,
        anomalies: Vec<Anomaly>,
    ) -> Self {
        entries.sort_unstable_by(|a, b| compare_paths_folders_first(&a.rel_path, &b.rel_path));
        let mut selection_origins = Vec::with_capacity(entries.len());
        let mut selected_files_count = 0;
        let mut selected_bytes = 0_u64;
        for entry in &entries {
            if entry.is_selected {
                selected_files_count += 1;
                selected_bytes = selected_bytes.saturating_add(entry.size_bytes);
                selection_origins.push(SelectionOrigin::Manual);
            } else {
                selection_origins.push(SelectionOrigin::Unselected);
            }
        }
        Self {
            root,
            entries,
            selection_origins,
            preset,
            anomalies,
            selected_files_count,
            auto_dependency_count: 0,
            selected_bytes,
        }
    }

    /// Возвращает корневую директорию проекта.
    #[inline]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Возвращает срез всех проиндексированных узлов файлов.
    #[inline]
    pub fn entries(&self) -> &[FileEntry] {
        &self.entries
    }

    /// Возвращает активный пресет проекта.
    #[inline]
    pub const fn preset(&self) -> &Preset {
        &self.preset
    }

    /// Возвращает список обнаруженных при индексации аномалий.
    #[inline]
    pub fn anomalies(&self) -> &[Anomaly] {
        &self.anomalies
    }

    /// Возвращает текущее количество выбранных файлов (пересчитывается мгновенно).
    #[inline]
    pub const fn selected_files_count(&self) -> usize {
        self.selected_files_count
    }

    /// Возвращает количество файлов, автоматически подтянутых графом зависимостей.
    #[inline]
    pub const fn auto_dependency_count(&self) -> usize {
        self.auto_dependency_count
    }

    /// Возвращает происхождение выбора для файла с индексом `idx`.
    #[inline]
    pub fn selection_origin(&self, idx: usize) -> SelectionOrigin {
        self.selection_origins.get(idx).copied().unwrap_or(SelectionOrigin::Unselected)
    }

    /// Возвращает происхождение выбора по относительному пути за $O(\log N)$.
    #[inline]
    pub fn selection_origin_for_path(&self, rel_path: &str) -> SelectionOrigin {
        self.entries
            .binary_search_by(|e| compare_paths_folders_first(e.rel_path.as_str(), rel_path))
            .ok()
            .map_or(SelectionOrigin::Unselected, |idx| self.selection_origin(idx))
    }

    /// Возвращает индексы всех файлов, выбранных вручную (источники для BFS-замыкания).
    #[inline]
    pub fn manual_selected_indices(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(
            self.selected_files_count.saturating_sub(self.auto_dependency_count),
        );
        for (idx, &origin) in self.selection_origins.iter().enumerate() {
            if origin.is_manual() {
                out.push(idx);
            }
        }
        out
    }

    /// Возвращает суммарный размер выбранных файлов в байтах (без учёта маркеров шаблона).
    #[inline]
    pub const fn selected_bytes(&self) -> u64 {
        self.selected_bytes
    }

    /// Оценивает итоговый размер упакованного буфера в байтах (с учётом маркеров шаблона) за $O(1)$.
    #[inline]
    pub fn estimated_pack_capacity_bytes(&self) -> u64 {
        let marker_overhead =
            (self.selected_files_count * self.preset.template.fixed_marker_bytes_per_file()) as u64;
        self.selected_bytes.saturating_add(marker_overhead)
    }

    /// Переключает выбор одного файла по относительному пути за $O(\log N)$ (через бинарный поиск).
    /// Возвращает `true`, если состояние файла изменилось.
    pub fn set_file_selected(&mut self, rel_path: &str, selected: bool) -> bool {
        let Ok(idx) = self
            .entries
            .binary_search_by(|e| compare_paths_folders_first(e.rel_path.as_str(), rel_path))
        else {
            return false;
        };
        let is_allowed_secret = self.preset.is_secret_explicitly_allowed(rel_path);
        let prev_origin = self.selection_origin(idx);
        let Some(entry) = self.entries.get_mut(idx) else {
            return false;
        };
        let size = entry.size_bytes;
        let changed_selected = entry.set_selected(selected, is_allowed_secret);
        let now_selected = entry.is_selected;

        if !changed_selected {
            if selected
                && now_selected
                && prev_origin.auto_depth().is_some()
                && let Some(slot) = self.selection_origins.get_mut(idx)
            {
                *slot = SelectionOrigin::Manual;
                self.auto_dependency_count = self.auto_dependency_count.saturating_sub(1);
                return true;
            }
            return false;
        }

        if now_selected {
            self.selected_files_count += 1;
            self.selected_bytes = self.selected_bytes.saturating_add(size);
            if let Some(slot) = self.selection_origins.get_mut(idx) {
                *slot = SelectionOrigin::Manual;
            }
        } else {
            self.selected_files_count = self.selected_files_count.saturating_sub(1);
            self.selected_bytes = self.selected_bytes.saturating_sub(size);
            if prev_origin.auto_depth().is_some() {
                self.auto_dependency_count = self.auto_dependency_count.saturating_sub(1);
            }
            if let Some(slot) = self.selection_origins.get_mut(idx) {
                *slot = SelectionOrigin::Unselected;
            }
        }
        true
    }

    /// Каскадно включает или выключает все файлы внутри указанной директории (`dir_prefix`)
    /// без обращения к диску (выполняется быстрее `1 мс` на 50 000 файлов для Сценария A2).
    /// Возвращает число файлов, изменивших своё состояние.
    pub fn set_directory_selected(&mut self, dir_prefix: &str, selected: bool) -> usize {
        let clean_prefix = dir_prefix.trim_matches('/');
        let has_allowed_secrets = !self.preset.explicitly_allowed_secrets.is_empty();
        let allowed_secrets = &self.preset.explicitly_allowed_secrets;
        let start_idx = if clean_prefix.is_empty() {
            0
        } else {
            self.entries.partition_point(|e| {
                compare_entry_with_dir_prefix(&e.rel_path, clean_prefix) == Ordering::Less
            })
        };
        let mut changed_count = 0;
        let len = self.entries.len();
        for idx in start_idx..len {
            let Some(entry) = self.entries.get_mut(idx) else {
                break;
            };
            if !clean_prefix.is_empty() {
                let inside = entry.rel_path.starts_with(clean_prefix)
                    && entry.rel_path.as_bytes().get(clean_prefix.len()).copied() == Some(b'/');
                if !inside {
                    break;
                }
            }
            let is_allowed_secret =
                has_allowed_secrets && allowed_secrets.iter().any(|s| s == &entry.rel_path);
            let prev_origin =
                self.selection_origins.get(idx).copied().unwrap_or(SelectionOrigin::Unselected);
            let size = entry.size_bytes;
            if entry.set_selected(selected, is_allowed_secret) {
                changed_count += 1;
                if entry.is_selected {
                    self.selected_files_count += 1;
                    self.selected_bytes = self.selected_bytes.saturating_add(size);
                    if let Some(slot) = self.selection_origins.get_mut(idx) {
                        *slot = SelectionOrigin::Manual;
                    }
                } else {
                    self.selected_files_count = self.selected_files_count.saturating_sub(1);
                    self.selected_bytes = self.selected_bytes.saturating_sub(size);
                    if prev_origin.auto_depth().is_some() {
                        self.auto_dependency_count = self.auto_dependency_count.saturating_sub(1);
                    }
                    if let Some(slot) = self.selection_origins.get_mut(idx) {
                        *slot = SelectionOrigin::Unselected;
                    }
                }
            } else if selected
                && entry.is_selected
                && prev_origin.auto_depth().is_some()
                && let Some(slot) = self.selection_origins.get_mut(idx)
            {
                *slot = SelectionOrigin::Manual;
                self.auto_dependency_count = self.auto_dependency_count.saturating_sub(1);
                changed_count += 1;
            }
        }
        changed_count
    }

    /// Снимает выделение со всех автоматически подтянутых зависимостей, не трогая ручной выбор.
    pub fn clear_auto_dependencies(&mut self) -> usize {
        if self.auto_dependency_count == 0 {
            return 0;
        }
        let mut cleared = 0_usize;
        for (entry, origin) in self.entries.iter_mut().zip(self.selection_origins.iter_mut()) {
            if origin.auto_depth().is_some() {
                if entry.is_selected {
                    entry.is_selected = false;
                    self.selected_files_count = self.selected_files_count.saturating_sub(1);
                    self.selected_bytes = self.selected_bytes.saturating_sub(entry.size_bytes);
                }
                *origin = SelectionOrigin::Unselected;
                cleared += 1;
            }
        }
        self.auto_dependency_count = 0;
        cleared
    }

    /// Атомарно заменяет множество автозависимостей новым списком `(entry_idx, min_depth)`.
    /// Файлы, выбранные вручную (`SelectionOrigin::Manual`), никогда не сбрасываются.
    pub fn apply_auto_dependencies(&mut self, auto_deps: &[(usize, u8)]) -> usize {
        let _ = self.clear_auto_dependencies();
        let threshold = self.preset.large_file_threshold_bytes;
        let has_allowed_secrets = !self.preset.explicitly_allowed_secrets.is_empty();
        let mut added = 0_usize;

        for &(idx, depth) in auto_deps {
            if self.selection_origins.get(idx).copied() != Some(SelectionOrigin::Unselected) {
                continue;
            }
            let Some(entry) = self.entries.get_mut(idx) else {
                continue;
            };
            let is_allowed_secret = has_allowed_secrets
                && self.preset.explicitly_allowed_secrets.iter().any(|s| s == &entry.rel_path);
            if !entry.can_select(is_allowed_secret) || entry.size_bytes > threshold {
                continue;
            }
            if entry.set_selected(true, is_allowed_secret) {
                self.selected_files_count += 1;
                self.auto_dependency_count += 1;
                self.selected_bytes = self.selected_bytes.saturating_add(entry.size_bytes);
                if let Some(slot) = self.selection_origins.get_mut(idx) {
                    *slot = SelectionOrigin::AutoDependency { min_depth: depth.max(1) };
                }
                added += 1;
            }
        }
        added
    }

    /// Возвращает список относительных путей всех выбранных пользователем файлов в алфавитном порядке.
    #[inline]
    pub fn selected_rel_paths(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.selected_files_count);
        for entry in &self.entries {
            if entry.is_selected {
                out.push(entry.rel_path.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::Project;
    use crate::packing::aggregates::file_entry::FileEntry;
    use crate::preset::models::preset::Preset;
    use crate::shared_kernel::fs::file_kind::FileKind;

    #[test]
    fn toggling_directory_updates_counts_and_respects_locked_secrets() {
        let entries = vec![
            FileEntry::new("crates/ui/src/lib.rs".to_owned(), 1000, FileKind::SourceCode),
            FileEntry::new("crates/ui/src/view.rs".to_owned(), 2000, FileKind::SourceCode),
            FileEntry::new("crates/core/src/lib.rs".to_owned(), 500, FileKind::SourceCode),
            FileEntry::new_blocked_secret(
                "crates/ui/.env".to_owned(),
                120,
                "DotEnvFile".to_owned(),
            ),
        ];

        let mut project =
            Project::new(PathBuf::from("/workspace"), entries, Preset::default(), Vec::new());

        assert_eq!(project.selected_files_count(), 3);
        assert_eq!(project.selected_bytes(), 3500);

        // Выключаем директорию crates/ui
        let changed = project.set_directory_selected("crates/ui", false);
        assert_eq!(changed, 2);
        assert_eq!(project.selected_files_count(), 1);
        assert_eq!(project.selected_bytes(), 500);

        // Включаем обратно crates/ui — секрет crates/ui/.env НЕ должен включиться!
        let changed_back = project.set_directory_selected("crates/ui", true);
        assert_eq!(changed_back, 2);
        assert_eq!(project.selected_files_count(), 3);
        assert_eq!(project.selected_bytes(), 3500);

        assert!(!project.set_file_selected("crates/ui/.env", true));
    }
}
