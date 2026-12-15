//! Доменный сервис BFS-замыкания зависимостей с учётом глубины, лимита, циклов и `SecretGuard`.

use std::collections::VecDeque;

use crate::packing::aggregates::project::Project;
use crate::packing::values::dependency_graph::{DependencyClosureReport, DependencyGraph, FileId};
use crate::preset::models::preset::{
    DependencyDirection, DependencyExpansionConfig, DependencyUiBehavior,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct DependencyResolver;

impl DependencyResolver {
    /// Вычисляет BFS-замыкание зависимостей от всех вручную выбранных файлов проекта (`Manual`).
    pub fn compute_closure(
        graph: &DependencyGraph,
        project: &Project,
        config: &DependencyExpansionConfig,
    ) -> DependencyClosureReport {
        if !config.enabled
            || graph.is_empty()
            || config.max_depth == 0
            || config.max_added_files == 0
        {
            return DependencyClosureReport::default();
        }
        let seeds = project.manual_selected_indices();
        Self::compute_closure_from_seeds(graph, project, &seeds, config)
    }

    /// Вычисляет BFS-замыкание от заданного списка стартовых индексов `seed_indices`.
    pub fn compute_closure_from_seeds(
        graph: &DependencyGraph,
        project: &Project,
        seed_indices: &[usize],
        config: &DependencyExpansionConfig,
    ) -> DependencyClosureReport {
        let entries = project.entries();
        let node_count = entries.len().min(graph.file_count());
        if !config.enabled
            || node_count == 0
            || seed_indices.is_empty()
            || config.max_depth == 0
            || config.max_added_files == 0
        {
            return DependencyClosureReport::default();
        }

        let preset = project.preset();
        let has_allowed_secrets = !preset.explicitly_allowed_secrets.is_empty();
        let mut visited = vec![false; node_count];
        let mut queue: VecDeque<(usize, u8)> = VecDeque::with_capacity(seed_indices.len() * 2);

        for &seed in seed_indices {
            if seed < node_count
                && let Some(slot) = visited.get_mut(seed)
                && !*slot
            {
                *slot = true;
                queue.push_back((seed, 0));
            }
        }

        let mut added: Vec<(FileId, u8)> = Vec::with_capacity(config.max_added_files.min(64));
        let mut skipped_due_to_limit = 0_usize;

        while let Some((curr_idx, depth)) = queue.pop_front() {
            if depth >= config.max_depth {
                continue;
            }
            let Some(curr_id) = FileId::from_usize(curr_idx) else {
                continue;
            };
            let next_depth = depth.saturating_add(1);

            let (first_neighbors, second_neighbors): (&[FileId], &[FileId]) = match config.direction
            {
                DependencyDirection::Outgoing => (graph.outgoing(curr_id), &[]),
                DependencyDirection::Incoming => (graph.incoming(curr_id), &[]),
                DependencyDirection::Both => (graph.outgoing(curr_id), graph.incoming(curr_id)),
            };

            for &neighbor_id in first_neighbors.iter().chain(second_neighbors.iter()) {
                let next_idx = neighbor_id.as_usize();
                if next_idx >= node_count {
                    continue;
                }
                if visited.get(next_idx).copied().unwrap_or(true) {
                    continue;
                }
                if let Some(slot) = visited.get_mut(next_idx) {
                    *slot = true;
                }

                let Some(entry) = entries.get(next_idx) else {
                    continue;
                };
                let is_allowed_secret =
                    has_allowed_secrets && preset.is_secret_explicitly_allowed(&entry.rel_path);
                if !entry.can_select(is_allowed_secret)
                    || entry.size_bytes > preset.large_file_threshold_bytes
                {
                    continue;
                }

                if added.len() >= config.max_added_files {
                    skipped_due_to_limit += 1;
                    continue;
                }

                added.push((neighbor_id, next_depth));
                queue.push_back((next_idx, next_depth));
            }
        }

        DependencyClosureReport { added, skipped_due_to_limit }
    }

    /// Синхронизирует состояние автозависимостей в `Project` в соответствии с `config.ui_behavior`.
    pub fn sync_project_auto_dependencies(
        project: &mut Project,
        graph: &DependencyGraph,
        config: &DependencyExpansionConfig,
    ) -> DependencyClosureReport {
        if !config.enabled {
            let _ = project.clear_auto_dependencies();
            return DependencyClosureReport::default();
        }

        let report = Self::compute_closure(graph, project, config);
        match config.ui_behavior {
            DependencyUiBehavior::MarkAutoInTree => {
                let pairs: Vec<(usize, u8)> =
                    report.added.iter().map(|&(id, d)| (id.as_usize(), d)).collect();
                let _ = project.apply_auto_dependencies(&pairs);
            }
            DependencyUiBehavior::ExpandOnPackOnly => {
                let _ = project.clear_auto_dependencies();
            }
        }
        report
    }
}
