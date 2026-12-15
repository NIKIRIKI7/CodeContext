#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::wildcard_imports,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

use std::fmt::Write as _;
use std::path::PathBuf;

use core::packing::aggregates::file_entry::FileEntry;
use core::packing::aggregates::project::{Project, SelectionOrigin};
use core::packing::ports::analyzer::DependencyGraphPort as _;
use core::packing::ports::clipboard::{ClipboardPort, ClipboardPortError};
use core::packing::services::intelligence::dependency_resolver::DependencyResolver;
use core::packing::services::pack_service::PackService;
use core::packing::values::dependency_graph::{
    DependencyEdge, DependencyEdgeKind, DependencyGraph, FileId,
};
use core::preset::models::preset::{
    DependencyDirection, DependencyExpansionConfig, DependencyRenderMode, DependencyUiBehavior,
    Preset,
};
use core::shared_kernel::fs::file_kind::FileKind;
use proptest::prelude::*;
use scanner::{CodeDependencyAnalyzer, CodeSkeletonizer, IgnoreFileScanner};

struct NoopClipboard;

impl ClipboardPort for NoopClipboard {
    fn copy_text(&self, _text: &str) -> Result<(), ClipboardPortError> {
        Ok(())
    }
}

fn build_project_and_graph(
    files: &[(&str, &str, FileKind)],
) -> (Project, DependencyGraph, Vec<(String, String)>) {
    let entries: Vec<FileEntry> = files
        .iter()
        .map(|&(p, c, kind)| {
            if kind == FileKind::Secret {
                FileEntry::new_blocked_secret(
                    p.to_owned(),
                    c.len() as u64,
                    "SecretGuard".to_owned(),
                )
            } else {
                FileEntry::new(p.to_owned(), c.len() as u64, kind)
            }
        })
        .collect();
    let mut project =
        Project::new(PathBuf::from("/workspace"), entries, Preset::default(), Vec::new());
    project.set_directory_selected("", false);

    let hydrated: Vec<(String, String)> =
        files.iter().map(|&(p, c, _)| (p.to_owned(), c.to_owned())).collect();
    let indexed_paths: Vec<&str> = project.entries().iter().map(|e| e.rel_path.as_str()).collect();
    let graph = CodeDependencyAnalyzer::new().build_dependency_graph(&indexed_paths, &hydrated);
    (project, graph, hydrated)
}

#[test]
fn cycles_self_loops_and_diamond_graph_terminate_deterministically() {
    let files = [
        (
            "src/a.ts",
            "import { b } from './b';\nimport { c } from './c';\nimport { a } from './a';\n",
            FileKind::SourceCode,
        ),
        ("src/b.ts", "import { d } from './d';\n", FileKind::SourceCode),
        ("src/c.ts", "import { d } from './d';\n", FileKind::SourceCode),
        ("src/d.ts", "import { a } from './a';\nexport const d = 1;\n", FileKind::SourceCode),
    ];
    let (mut project, graph, _) = build_project_and_graph(&files);
    project.set_file_selected("src/a.ts", true);

    let cfg = DependencyExpansionConfig {
        enabled: true,
        max_depth: 3,
        direction: DependencyDirection::Outgoing,
        max_added_files: 30,
        render_mode: DependencyRenderMode::SameAsPrimary,
        ui_behavior: DependencyUiBehavior::MarkAutoInTree,
    };

    let report = DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(report.added_count(), 3);
    assert_eq!(report.skipped_due_to_limit, 0);
    assert_eq!(project.selected_files_count(), 4);
    assert_eq!(project.auto_dependency_count(), 3);
    assert_eq!(project.selection_origin_for_path("src/a.ts"), SelectionOrigin::Manual);
    assert_eq!(
        project.selection_origin_for_path("src/b.ts"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );
    assert_eq!(
        project.selection_origin_for_path("src/d.ts"),
        SelectionOrigin::AutoDependency { min_depth: 2 }
    );
}

#[test]
fn state_hygiene_unchecking_primary_clears_only_unneeded_auto_dependencies() {
    let files = [
        ("src/a.ts", "import { d } from './d';\n", FileKind::SourceCode),
        ("src/b.ts", "import { d } from './d';\n", FileKind::SourceCode),
        ("src/d.ts", "export const d = 42;\n", FileKind::SourceCode),
    ];
    let (mut project, graph, _) = build_project_and_graph(&files);
    let cfg = DependencyExpansionConfig {
        enabled: true,
        max_depth: 2,
        ..DependencyExpansionConfig::default()
    };

    // 1. Выбрали только a -> подтянулся d; сняли a -> d снялся
    project.set_file_selected("src/a.ts", true);
    DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(project.selected_files_count(), 2);

    project.set_file_selected("src/a.ts", false);
    DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(project.selected_files_count(), 0);

    // 2. Выбрали a и b -> сняли a -> d остался (нужен для b)
    project.set_file_selected("src/a.ts", true);
    project.set_file_selected("src/b.ts", true);
    DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(project.selected_files_count(), 3);

    project.set_file_selected("src/a.ts", false);
    DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(project.selected_files_count(), 2);
    assert_eq!(
        project.selection_origin_for_path("src/d.ts"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );

    // 3. Пометили d вручную -> сняли b -> d остался Manual
    project.set_file_selected("src/d.ts", true);
    project.set_file_selected("src/b.ts", false);
    DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(project.selected_files_count(), 1);
    assert_eq!(project.selection_origin_for_path("src/d.ts"), SelectionOrigin::Manual);
}

#[test]
fn barrel_explosion_respects_max_added_files_and_false_imports_in_comments_are_ignored() {
    let mut raw_files: Vec<(String, String)> = Vec::new();
    let mut barrel_body = String::new();
    for i in 0..40 {
        let mod_path = format!("src/items/item_{i:02}.ts");
        raw_files.push((mod_path, format!("export const v_{i} = {i};\n")));
        let _ = writeln!(barrel_body, "export * from './item_{i:02}';");
    }
    raw_files.push(("src/items/index.ts".to_owned(), barrel_body));
    raw_files.push((
        "src/entry.ts".to_owned(),
        concat!(
            "// import { x } from './secret_fake';\n",
            "const s = \"import './secret_fake'\";\n",
            "import * as items from './items';\n",
            "import logo from './logo.png';\n",
            "import escape from '../../outside.ts';\n"
        )
        .to_owned(),
    ));
    raw_files.push(("src/secret_fake.ts".to_owned(), "export const x = 1;\n".to_owned()));

    let mut entries: Vec<FileEntry> = raw_files
        .iter()
        .map(|(p, c)| FileEntry::new(p.clone(), c.len() as u64, FileKind::SourceCode))
        .collect();
    entries.push(FileEntry::new("src/logo.png".to_owned(), 100, FileKind::Binary));
    entries.push(FileEntry::new_blocked_secret(".env".to_owned(), 32, "DotEnvFile".to_owned()));

    let mut project =
        Project::new(PathBuf::from("/workspace"), entries, Preset::default(), Vec::new());
    project.set_directory_selected("", false);
    project.set_file_selected("src/entry.ts", true);

    let indexed_paths: Vec<&str> = project.entries().iter().map(|e| e.rel_path.as_str()).collect();
    let graph = CodeDependencyAnalyzer::new().build_dependency_graph(&indexed_paths, &raw_files);

    let cfg = DependencyExpansionConfig {
        enabled: true,
        max_depth: 3,
        direction: DependencyDirection::Outgoing,
        max_added_files: 10,
        render_mode: DependencyRenderMode::SameAsPrimary,
        ui_behavior: DependencyUiBehavior::MarkAutoInTree,
    };

    let report = DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
    assert_eq!(report.added_count(), 10);
    assert!(report.is_limit_reached());
    assert_eq!(
        project.selection_origin_for_path("src/secret_fake.ts"),
        SelectionOrigin::Unselected
    );
    assert_eq!(project.selection_origin_for_path("src/logo.png"), SelectionOrigin::Unselected);
    assert_eq!(project.selection_origin_for_path(".env"), SelectionOrigin::Unselected);
}

#[test]
fn csharp_namespace_pruning_pulls_only_referenced_types_not_entire_namespace() {
    let files = [
        (
            "Services/OrderService.cs",
            concat!(
                "using App.Models;\n",
                "namespace App.Services;\n",
                "public class OrderService {\n",
                "    public Order Create(Customer c) { return new Order(c); }\n",
                "}\n"
            ),
            FileKind::SourceCode,
        ),
        (
            "Models/Order.cs",
            "namespace App.Models;\npublic class Order { public Order(Customer c) {} }\n",
            FileKind::SourceCode,
        ),
        (
            "Models/Customer.cs",
            "namespace App.Models;\npublic class Customer { public string Name { get; set; } }\n",
            FileKind::SourceCode,
        ),
        (
            "Models/UnrelatedAuditLog.cs",
            "namespace App.Models;\npublic class UnrelatedAuditLog { public int Id { get; set; } }\n",
            FileKind::SourceCode,
        ),
    ];

    let (mut project, graph, _) = build_project_and_graph(&files);
    project.set_file_selected("Services/OrderService.cs", true);

    let cfg = DependencyExpansionConfig {
        enabled: true,
        max_depth: 1,
        ..DependencyExpansionConfig::default()
    };
    let report = DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);

    assert_eq!(report.added_count(), 2);
    assert_eq!(
        project.selection_origin_for_path("Models/Order.cs"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );
    assert_eq!(
        project.selection_origin_for_path("Models/Customer.cs"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );
    assert_eq!(
        project.selection_origin_for_path("Models/UnrelatedAuditLog.cs"),
        SelectionOrigin::Unselected
    );
}

#[test]
fn rust_workspace_tsconfig_aliases_python_and_mixed_signatures_packing_work_together() {
    let files = [
        ("crates/core/Cargo.toml", "[package]\nname = \"my-core\"\n", FileKind::Configuration),
        (
            "crates/core/src/math.rs",
            "pub fn add_secret_impl(a: i32, b: i32) -> i32 {\n    let internal_step = a + b;\n    internal_step\n}\n",
            FileKind::SourceCode,
        ),
        (
            "crates/app/src/main.rs",
            "use my_core::math::add_secret_impl;\nfn main() {\n    let x = add_secret_impl(1, 2);\n    println!(\"{x}\");\n}\n",
            FileKind::SourceCode,
        ),
        (
            "tsconfig.json",
            "{ \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"web/src/*\"] } } }\n",
            FileKind::Configuration,
        ),
        (
            "web/src/ui/Button.tsx",
            "export const Button = () => { return <button>Hi</button>; };\n",
            FileKind::SourceCode,
        ),
        (
            "web/src/App.tsx",
            "import { Button } from '@/ui/Button';\nexport const App = () => <Button />;\n",
            FileKind::SourceCode,
        ),
        (
            "pypkg/utils/calc.py",
            "def double(x: int) -> int:\n    return x * 2\n",
            FileKind::SourceCode,
        ),
        ("pypkg/api/handler.py", "from ..utils.calc import double\n", FileKind::SourceCode),
    ];

    let (mut project, graph, hydrated) = build_project_and_graph(&files);
    project.set_file_selected("crates/app/src/main.rs", true);
    project.set_file_selected("web/src/App.tsx", true);
    project.set_file_selected("pypkg/api/handler.py", true);

    let mut preset = Preset::default_code_preset();
    preset.dependencies = DependencyExpansionConfig {
        enabled: true,
        max_depth: 2,
        direction: DependencyDirection::Outgoing,
        max_added_files: 20,
        render_mode: DependencyRenderMode::SignaturesOnly,
        ui_behavior: DependencyUiBehavior::MarkAutoInTree,
    };

    let report = DependencyResolver::sync_project_auto_dependencies(
        &mut project,
        &graph,
        &preset.dependencies,
    );
    assert_eq!(report.added_count(), 3);
    assert_eq!(
        project.selection_origin_for_path("crates/core/src/math.rs"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );
    assert_eq!(
        project.selection_origin_for_path("web/src/ui/Button.tsx"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );
    assert_eq!(
        project.selection_origin_for_path("pypkg/utils/calc.py"),
        SelectionOrigin::AutoDependency { min_depth: 1 }
    );

    let service = PackService::with_analyzers(
        IgnoreFileScanner::new(),
        NoopClipboard,
        CodeSkeletonizer::new(),
        CodeDependencyAnalyzer::new(),
    );
    let pack = service.pack_from_hydrated_cache_with_graph(
        &project,
        &preset,
        &hydrated,
        Some(&graph),
        0,
        &[],
    );
    let text = pack.primary_text();

    // Основной файл `main.rs` — ПОЛНЫЙ код:
    assert!(text.contains("let x = add_secret_impl(1, 2);"));
    // Зависимость `math.rs` — ТОЛЬКО СИГНАТУРА (тело свёрнуто!):
    assert!(text.contains("pub fn add_secret_impl(a: i32, b: i32) -> i32 { /* ... */ }"));
    assert!(!text.contains("internal_step"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]

    #[test]
    fn prop_bfs_closure_respects_budget_depth_and_never_includes_secrets_or_duplicates(
        node_count in 2_usize..25,
        raw_edges in prop::collection::vec((0_u32..25, 0_u32..25), 0..80),
        max_depth in 1_u8..=5,
        max_added in 1_usize..=15,
    ) {
        let entries: Vec<FileEntry> = (0..node_count)
            .map(|i| {
                if i % 7 == 6 {
                    FileEntry::new_blocked_secret(
                        format!("sec_{i:02}/.env"),
                        64,
                        "DotEnvFile".to_owned(),
                    )
                } else {
                    FileEntry::new(format!("src/f_{i:02}.rs"), 256, FileKind::SourceCode)
                }
            })
            .collect();
        let mut project =
            Project::new(PathBuf::from("/workspace"), entries, Preset::default(), Vec::new());
        project.set_directory_selected("", false);
        let _ = project.set_file_selected("src/f_00.rs", true);

        let node_count_u32 = u32::try_from(node_count).unwrap_or(1);
        let edges: Vec<DependencyEdge> = raw_edges
            .into_iter()
            .map(|(a, b)| {
                DependencyEdge::new(
                    FileId(a % node_count_u32),
                    FileId(b % node_count_u32),
                    DependencyEdgeKind::Import,
                )
            })
            .collect();
        let graph = DependencyGraph::from_edges(node_count, &edges);

        let cfg = DependencyExpansionConfig {
            enabled: true,
            max_depth,
            direction: DependencyDirection::Both,
            max_added_files: max_added,
            render_mode: DependencyRenderMode::SameAsPrimary,
            ui_behavior: DependencyUiBehavior::MarkAutoInTree,
        };

        let report = DependencyResolver::sync_project_auto_dependencies(&mut project, &graph, &cfg);
        prop_assert!(report.added_count() <= max_added);

        let mut seen = std::collections::HashSet::new();
        for (id, depth) in &report.added {
            prop_assert!(*depth >= 1 && *depth <= max_depth);
            prop_assert!(seen.insert(*id));
            let entry = &project.entries()[id.as_usize()];
            prop_assert_ne!(entry.kind, FileKind::Secret);
        }
    }
}
