use std::path::Path;

use thiserror::Error;

use crate::packing::aggregates::file_entry::FileEntry;
use crate::packing::aggregates::pack_result::PackResult;
use crate::packing::aggregates::project::{Project, compare_paths_folders_first};
use crate::packing::ports::analyzer::{
    CodeSkeletonPort, DependencyGraphPort, EmptyDependencyGraphBuilder, PassthroughSkeletonizer,
};
use crate::packing::ports::clipboard::{ClipboardPort, ClipboardPortError};
use crate::packing::ports::scanner::{FileScannerPort, HydrateReport, ScannerPortError};
use crate::packing::services::chunker::Chunker;
use crate::packing::services::intelligence::dependency_resolver::DependencyResolver;
use crate::packing::services::secret_guard::SecretGuard;
use crate::packing::values::dependency_graph::DependencyGraph;
use crate::preset::models::preset::{DependencyRenderMode, DependencyUiBehavior, Preset};
use crate::preset::models::template::PackContentMode;
use crate::shared_kernel::execution::anomaly::Anomaly;
use crate::shared_kernel::execution::cancel_token::CancelToken;
use crate::shared_kernel::fs::file_kind::FileKind;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PackServiceError {
    #[error(transparent)]
    Scanner(#[from] ScannerPortError),
    #[error(transparent)]
    Clipboard(#[from] ClipboardPortError),
}

#[derive(Debug, Clone)]
pub struct PackService<S, C, K = PassthroughSkeletonizer, D = EmptyDependencyGraphBuilder> {
    scanner: S,
    clipboard: C,
    skeletonizer: K,
    dep_builder: D,
}

impl<S, C> PackService<S, C, PassthroughSkeletonizer, EmptyDependencyGraphBuilder>
where
    S: FileScannerPort,
    C: ClipboardPort,
{
    #[inline]
    pub const fn new(scanner: S, clipboard: C) -> Self {
        Self {
            scanner,
            clipboard,
            skeletonizer: PassthroughSkeletonizer,
            dep_builder: EmptyDependencyGraphBuilder,
        }
    }
}

impl<S, C, K> PackService<S, C, K, EmptyDependencyGraphBuilder>
where
    S: FileScannerPort,
    C: ClipboardPort,
    K: CodeSkeletonPort,
{
    #[inline]
    pub const fn with_skeletonizer(scanner: S, clipboard: C, skeletonizer: K) -> Self {
        Self { scanner, clipboard, skeletonizer, dep_builder: EmptyDependencyGraphBuilder }
    }
}

impl<S, C, K, D> PackService<S, C, K, D>
where
    S: FileScannerPort,
    C: ClipboardPort,
    K: CodeSkeletonPort,
    D: DependencyGraphPort,
{
    #[inline]
    pub const fn with_analyzers(scanner: S, clipboard: C, skeletonizer: K, dep_builder: D) -> Self {
        Self { scanner, clipboard, skeletonizer, dep_builder }
    }

    pub fn build_dependency_graph(
        &self,
        project: &Project,
        hydrated_cache: &[(String, String)],
    ) -> DependencyGraph {
        let indexed_paths: Vec<&str> =
            project.entries().iter().map(|e| e.rel_path.as_str()).collect();
        self.dep_builder.build_dependency_graph(&indexed_paths, hydrated_cache)
    }

    pub fn index_project(
        &self,
        project_root: &Path,
        preset: Preset,
        from_untrusted_project_config: bool,
        cancel_token: &CancelToken,
    ) -> Result<Project, PackServiceError> {
        let effective_preset = if from_untrusted_project_config {
            preset.sanitized_from_untrusted_project_config()
        } else {
            preset
        };

        let walk_report = self.scanner.scan_index(project_root, &effective_preset, cancel_token)?;
        let mut entries = Vec::with_capacity(walk_report.entries.len());
        let mut anomalies = walk_report.anomalies;

        for raw in walk_report.entries {
            let (kind, secret_reason, secret_anomaly) =
                SecretGuard::classify_entry(&raw.rel_path, &effective_preset);

            if let Some(anomaly) = secret_anomaly {
                anomalies.push(anomaly);
            }

            let is_large_file = raw.size_bytes > effective_preset.large_file_threshold_bytes;
            if is_large_file && kind.is_packable_by_default() {
                anomalies.push(Anomaly::LargeFileWarning {
                    rel_path: raw.rel_path.clone(),
                    size_bytes: raw.size_bytes,
                    threshold_bytes: effective_preset.large_file_threshold_bytes,
                });
            }

            let mut entry = if let Some(reason) = secret_reason {
                let mut e = FileEntry::new_blocked_secret(
                    raw.rel_path,
                    raw.size_bytes,
                    reason.as_str().to_owned(),
                );
                if effective_preset.is_secret_explicitly_allowed(&e.rel_path) {
                    e.set_selected(true, true);
                }
                e
            } else {
                FileEntry::new(raw.rel_path, raw.size_bytes, kind)
            };

            if is_large_file {
                entry.is_selected = false;
            }

            entries.push(entry);
        }

        Ok(Project::new(project_root.to_path_buf(), entries, effective_preset, anomalies))
    }

    pub fn hydrate_selectable_files(
        &self,
        project: &Project,
        cancel_token: &CancelToken,
    ) -> Result<Vec<(String, String)>, PackServiceError> {
        let preset = project.preset();
        let selectable_paths: Vec<String> = project
            .entries()
            .iter()
            .filter(|e| e.can_select(preset.is_secret_explicitly_allowed(&e.rel_path)))
            .map(|e| e.rel_path.clone())
            .collect();

        let hydrate_report =
            self.scanner.read_selected_files(project.root(), &selectable_paths, cancel_token)?;

        let mut pairs: Vec<(String, String)> =
            hydrate_report.files.into_iter().map(|f| (f.rel_path, f.content)).collect();
        pairs.sort_unstable_by(|a, b| compare_paths_folders_first(&a.0, &b.0));
        Ok(pairs)
    }

    #[allow(clippy::unused_self)]
    pub fn pack_prompts_only(&self, preset: &Preset) -> PackResult {
        let chunks = Chunker::pack_into_chunks::<&str, &str>(&[], &preset.template, false, false);
        PackResult::new(chunks, 0, 0, 0, Vec::new())
    }

    #[inline]
    pub fn pack_from_hydrated_cache(
        &self,
        project: &Project,
        preset: &Preset,
        hydrated_cache: &[(String, String)],
        extra_skipped_binaries: usize,
        extra_anomalies: &[Anomaly],
    ) -> PackResult {
        self.pack_from_hydrated_cache_with_graph(
            project,
            preset,
            hydrated_cache,
            None,
            extra_skipped_binaries,
            extra_anomalies,
        )
    }

    pub fn pack_from_hydrated_cache_with_graph(
        &self,
        project: &Project,
        preset: &Preset,
        hydrated_cache: &[(String, String)],
        dependency_graph: Option<&DependencyGraph>,
        extra_skipped_binaries: usize,
        extra_anomalies: &[Anomaly],
    ) -> PackResult {
        let mut anomalies = project.anomalies().to_vec();
        anomalies.extend_from_slice(extra_anomalies);

        let mut blocked_secrets_count = project
            .entries()
            .iter()
            .filter(|e| e.kind == FileKind::Secret && !e.is_selected)
            .count();

        let skipped_binary_count =
            project.entries().iter().filter(|e| e.kind == FileKind::Binary).count()
                + extra_skipped_binaries;

        if preset.template.pack_content_mode == PackContentMode::PromptsOnly {
            let chunks =
                Chunker::pack_into_chunks::<&str, &str>(&[], &preset.template, false, false);
            return PackResult::new(
                chunks,
                0,
                blocked_secrets_count,
                skipped_binary_count,
                anomalies,
            );
        }

        if preset.template.pack_content_mode == PackContentMode::TreeOnly {
            return pack_tree_only_from_project(
                project,
                preset,
                blocked_secrets_count,
                skipped_binary_count,
                anomalies,
            );
        }

        let transient_dep_flags =
            compute_transient_pack_dep_flags(project, preset, dependency_graph);
        let deps_as_signatures = preset.dependencies.enabled
            && preset.dependencies.render_mode == DependencyRenderMode::SignaturesOnly;
        let has_mixed_skeleton = deps_as_signatures
            && (project.auto_dependency_count() > 0 || transient_dep_flags.is_some());

        let selected_items = collect_selected_hydrated_items(
            project,
            preset,
            hydrated_cache,
            transient_dep_flags.as_deref(),
            &mut blocked_secrets_count,
            &mut anomalies,
        );
        let packed_files_count = selected_items.len();

        let chunks = if has_mixed_skeleton {
            Chunker::pack_mixed_into_chunks_with_skeletonizer(
                &selected_items,
                &preset.template,
                preset.minify_code,
                preset.normalize_line_endings,
                &self.skeletonizer,
            )
        } else {
            let uniform_slices: Vec<(&str, &str)> =
                selected_items.into_iter().map(|(p, c, _)| (p, c)).collect();
            Chunker::pack_into_chunks_with_skeletonizer(
                &uniform_slices,
                &preset.template,
                preset.minify_code,
                preset.normalize_line_endings,
                &self.skeletonizer,
            )
        };

        PackResult::new(
            chunks,
            packed_files_count,
            blocked_secrets_count,
            skipped_binary_count,
            anomalies,
        )
    }

    pub fn pack_project(
        &self,
        project: &Project,
        cancel_token: &CancelToken,
    ) -> Result<PackResult, PackServiceError> {
        let preset = project.preset();
        if !preset.template.pack_content_mode.needs_file_contents() {
            if cancel_token.is_cancelled() {
                return Err(PackServiceError::Scanner(ScannerPortError::Cancelled));
            }
            return Ok(self.pack_from_hydrated_cache(project, preset, &[], 0, &[]));
        }

        let selected_paths = project.selected_rel_paths();
        let HydrateReport { files, skipped_binaries, anomalies: hydrate_anomalies } =
            self.scanner.read_selected_files(project.root(), &selected_paths, cancel_token)?;

        let hydrated_pairs: Vec<(String, String)> =
            files.into_iter().map(|f| (f.rel_path, f.content)).collect();

        Ok(self.pack_from_hydrated_cache(
            project,
            preset,
            &hydrated_pairs,
            skipped_binaries,
            &hydrate_anomalies,
        ))
    }

    pub fn pack_and_copy_to_clipboard(
        &self,
        project: &Project,
        cancel_token: &CancelToken,
    ) -> Result<PackResult, PackServiceError> {
        let result = self.pack_project(project, cancel_token)?;
        self.clipboard.copy_text(result.primary_text())?;
        Ok(result)
    }

    pub fn pack_headless(
        &self,
        project_root: &Path,
        preset: Preset,
        from_untrusted_project_config: bool,
        cancel_token: &CancelToken,
    ) -> Result<PackResult, PackServiceError> {
        let project =
            self.index_project(project_root, preset, from_untrusted_project_config, cancel_token)?;
        self.pack_and_copy_to_clipboard(&project, cancel_token)
    }
}

fn collect_selected_hydrated_items<'a>(
    project: &Project,
    preset: &Preset,
    hydrated_cache: &'a [(String, String)],
    transient_dep_flags: Option<&[bool]>,
    blocked_secrets_count: &mut usize,
    anomalies: &mut Vec<Anomaly>,
) -> Vec<(&'a str, &'a str, bool)> {
    let entries = project.entries();
    let has_allowed_secrets = !preset.explicitly_allowed_secrets.is_empty();
    let mut entry_cursor = 0_usize;
    let est_cap =
        project.selected_files_count().saturating_add(preset.dependencies.max_added_files);
    let mut out = Vec::with_capacity(est_cap);

    for (rel_path, content) in hydrated_cache {
        let Some(idx) = locate_entry_index(entries, &mut entry_cursor, rel_path) else {
            continue;
        };
        let is_auto_dep = project.selection_origin(idx).auto_depth().is_some()
            || transient_dep_flags.is_some_and(|flags| flags.get(idx).copied().unwrap_or(false));
        let is_included = entries.get(idx).is_some_and(|e| e.is_selected) || is_auto_dep;
        if !is_included {
            continue;
        }
        let secret_allowed = has_allowed_secrets && preset.is_secret_explicitly_allowed(rel_path);
        if !secret_allowed && let Some(reason) = SecretGuard::inspect_content_prefix(content) {
            *blocked_secrets_count += 1;
            anomalies.push(Anomaly::SecretBlocked {
                rel_path: rel_path.clone(),
                reason: reason.as_str().to_owned(),
            });
            continue;
        }
        out.push((rel_path.as_str(), content.as_str(), is_auto_dep));
    }

    out
}

#[inline]
fn locate_entry_index(entries: &[FileEntry], cursor: &mut usize, rel_path: &str) -> Option<usize> {
    while let Some(e) = entries.get(*cursor) {
        if compare_paths_folders_first(e.rel_path.as_str(), rel_path).is_lt() {
            *cursor += 1;
        } else {
            break;
        }
    }
    if let Some(e) = entries.get(*cursor)
        && e.rel_path == rel_path
    {
        return Some(*cursor);
    }
    entries.binary_search_by(|e| compare_paths_folders_first(e.rel_path.as_str(), rel_path)).ok()
}

fn compute_transient_pack_dep_flags(
    project: &Project,
    preset: &Preset,
    dependency_graph: Option<&DependencyGraph>,
) -> Option<Vec<bool>> {
    if !preset.dependencies.enabled
        || preset.dependencies.ui_behavior != DependencyUiBehavior::ExpandOnPackOnly
    {
        return None;
    }
    let graph = dependency_graph?;
    let report = DependencyResolver::compute_closure(graph, project, &preset.dependencies);
    if report.added.is_empty() {
        return None;
    }
    let mut flags = vec![false; project.entries().len()];
    for (id, _) in report.added {
        if let Some(slot) = flags.get_mut(id.as_usize()) {
            *slot = true;
        }
    }
    Some(flags)
}

fn pack_tree_only_from_project(
    project: &Project,
    preset: &Preset,
    blocked_secrets_count: usize,
    skipped_binary_count: usize,
    anomalies: Vec<Anomaly>,
) -> PackResult {
    let mut selected_tree_entries: Vec<(&str, &str)> =
        Vec::with_capacity(project.selected_files_count());
    for entry in project.entries() {
        if entry.is_selected {
            selected_tree_entries.push((entry.rel_path.as_str(), ""));
        }
    }
    let packed_files_count = selected_tree_entries.len();
    let chunks = Chunker::pack_into_chunks(&selected_tree_entries, &preset.template, false, false);
    PackResult::new(
        chunks,
        packed_files_count,
        blocked_secrets_count,
        skipped_binary_count,
        anomalies,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{PackService, PackServiceError};
    use crate::packing::aggregates::file_entry::FileEntry;
    use crate::packing::aggregates::project::Project;
    use crate::packing::ports::clipboard::{ClipboardPort, ClipboardPortError};
    use crate::packing::ports::scanner::{
        FileScannerPort, HydrateReport, ScanWalkReport, ScannerPortError,
    };
    use crate::preset::models::preset::Preset;
    use crate::preset::models::template::{PackContentMode, SystemPromptMode};
    use crate::shared_kernel::execution::cancel_token::CancelToken;
    use crate::shared_kernel::fs::file_kind::FileKind;

    struct NoReadScanner;

    impl FileScannerPort for NoReadScanner {
        fn scan_index(
            &self,
            _project_root: &Path,
            _preset: &Preset,
            _cancel_token: &CancelToken,
        ) -> Result<ScanWalkReport, ScannerPortError> {
            Ok(ScanWalkReport::default())
        }

        fn read_selected_files(
            &self,
            _project_root: &Path,
            _selected_rel_paths: &[String],
            _cancel_token: &CancelToken,
        ) -> Result<HydrateReport, ScannerPortError> {
            Err(ScannerPortError::IoError(
                "read_selected_files must not be invoked in PromptsOnly or TreeOnly mode"
                    .to_owned(),
            ))
        }
    }

    struct DummyClipboard;

    impl ClipboardPort for DummyClipboard {
        fn copy_text(&self, _text: &str) -> Result<(), ClipboardPortError> {
            Ok(())
        }
    }

    #[test]
    fn prompts_only_and_tree_only_skip_disk_reads_respect_cancel_and_hide_secrets() {
        let service = PackService::new(NoReadScanner, DummyClipboard);
        let entries = vec![
            FileEntry::new("crates/core/src/lib.rs".to_owned(), 256, FileKind::SourceCode),
            FileEntry::new("Cargo.toml".to_owned(), 128, FileKind::Configuration),
            FileEntry::new_blocked_secret(".env".to_owned(), 64, "DotEnvFile".to_owned()),
        ];

        let mut prompts_preset = Preset::default_code_preset();
        prompts_preset.template.pack_content_mode = PackContentMode::PromptsOnly;
        prompts_preset.template.system_prompt_preset = SystemPromptMode::SearchReplacePatch;
        let prompts_project =
            Project::new(PathBuf::from("/workspace"), entries.clone(), prompts_preset, Vec::new());

        let prompts_res = service.pack_project(&prompts_project, &CancelToken::new()).unwrap();
        assert_eq!(prompts_res.packed_files_count, 0);
        assert_eq!(prompts_res.blocked_secrets_count, 1);
        assert!(prompts_res.primary_text().contains("CODECONTEXT"));
        assert!(!prompts_res.primary_text().contains("Cargo.toml"));

        let mut tree_preset = Preset::default_code_preset();
        tree_preset.template.pack_content_mode = PackContentMode::TreeOnly;
        let tree_project =
            Project::new(PathBuf::from("/workspace"), entries, tree_preset, Vec::new());

        let tree_res = service.pack_project(&tree_project, &CancelToken::new()).unwrap();
        assert_eq!(tree_res.packed_files_count, 2);
        assert_eq!(tree_res.blocked_secrets_count, 1);
        assert!(tree_res.primary_text().contains("- crates/core/src/lib.rs\n"));
        assert!(tree_res.primary_text().contains("- Cargo.toml\n"));
        assert!(!tree_res.primary_text().contains(".env"));

        let cancelled = CancelToken::new();
        cancelled.cancel();
        let cancel_err = service.pack_project(&tree_project, &cancelled).unwrap_err();
        assert_eq!(cancel_err, PackServiceError::Scanner(ScannerPortError::Cancelled));
    }
}
