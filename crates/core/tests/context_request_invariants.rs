#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::wildcard_imports,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

use std::path::PathBuf;

use core::packing::aggregates::file_entry::FileEntry;
use core::packing::aggregates::project::Project;
use core::packing::services::intelligence::request_resolver::{
    ContextRequestResolver, RequestPathExtractorFn,
};
use core::packing::values::context_request::{RequestMatchKind, RequestSelectionStrategy};
use core::preset::models::preset::Preset;
use core::shared_kernel::fs::file_kind::FileKind;
use proptest::prelude::*;

fn build_sample_project() -> Project {
    let entries = vec![
        FileEntry::new("Cargo.toml".to_owned(), 512, FileKind::Configuration),
        FileEntry::new("Justfile".to_owned(), 256, FileKind::Configuration),
        FileEntry::new("crates/core/src/lib.rs".to_owned(), 400, FileKind::SourceCode),
        FileEntry::new(
            "crates/core/src/packing/services/pack_service.rs".to_owned(),
            2048,
            FileKind::SourceCode,
        ),
        FileEntry::new("crates/core/src/packing/mod.rs".to_owned(), 120, FileKind::SourceCode),
        FileEntry::new("crates/core_utils/src/lib.rs".to_owned(), 300, FileKind::SourceCode),
        FileEntry::new("crates/ui/src/mod.rs".to_owned(), 100, FileKind::SourceCode),
        FileEntry::new("assets/logo.png".to_owned(), 12_000, FileKind::Binary),
        FileEntry::new(".env.example".to_owned(), 80, FileKind::Configuration),
        FileEntry::new_blocked_secret(".env".to_owned(), 120, "DotEnvFile".to_owned()),
        FileEntry::new_blocked_secret(
            "crates/core/.env.production".to_owned(),
            140,
            "DotEnvFile".to_owned(),
        ),
        FileEntry::new_blocked_secret(
            "keys/id_rsa".to_owned(),
            1600,
            "SshOrPrivateKeyFile".to_owned(),
        ),
    ];

    Project::new(PathBuf::from("/workspace/CodeContext"), entries, Preset::default(), Vec::new())
}

#[test]
fn canonical_block_resolves_exact_case_insensitive_suffix_extensionless_and_deduplicates() {
    let project = build_sample_project();
    let ai_reply = concat!(
        "Чтобы точно исправить баг, мне нужны следующие файлы:\n\n",
        "=== REQUEST FILES ===\n",
        "./crates/core/src/lib.rs\n",
        "crates\\core\\src\\lib.rs:12-45\n",
        "CodeContext/crates/core/src/lib.rs#L10-L25\n",
        "cargo.toml\n",
        "Justfile\n",
        "pack_service.rs\n",
        ".env.example\n",
        "=== END REQUEST ===\n\n",
        "Также можно посмотреть https://github.com/NIKIRIKI7/CodeContext/blob/main/README.md\n"
    );

    let res = ContextRequestResolver::resolve_for_project(&project, ai_reply);
    assert!(res.blocked_sandbox.is_empty());
    assert!(res.blocked_secrets.is_empty());
    assert!(res.ambiguous.is_empty());
    assert!(res.not_found.is_empty());

    let matched_paths = res.matched_rel_paths();
    assert_eq!(
        matched_paths,
        vec![
            "crates/core/src/lib.rs",
            "Cargo.toml",
            "Justfile",
            "crates/core/src/packing/services/pack_service.rs",
            ".env.example",
        ]
    );
    assert_eq!(res.matched[0].match_kind, RequestMatchKind::ExactPath);
    assert_eq!(res.matched[1].match_kind, RequestMatchKind::CaseInsensitivePath);
    assert_eq!(res.matched[3].match_kind, RequestMatchKind::UniqueSuffix);
}

#[test]
fn sandbox_blocks_traversal_absolute_unc_drives_ads_and_nul() {
    let project = build_sample_project();
    let hostile_reply = concat!(
        "=== REQUEST FILES ===\n",
        "../../etc/passwd\n",
        "..\\outside.rs\n",
        "crates/core/../../../outside.rs\n",
        "/etc/passwd\n",
        "\\Windows\\System32\\drivers\\etc\\hosts\n",
        "\\\\evil-server\\share\\malware.rs\n",
        "\\\\?\\C:\\Windows\\win.ini\n",
        "C:\\Users\\Admin\\.ssh\\id_rsa\n",
        "D:relative_drive.rs\n",
        "crates/core/src/lib.rs:hidden_ads_stream\n",
        "src/main\0.rs\n",
        "=== END REQUEST ===\n"
    );

    let res = ContextRequestResolver::resolve_for_project(&project, hostile_reply);
    assert!(res.matched.is_empty());
    assert_eq!(res.blocked_sandbox.len(), 11);
}

#[test]
fn secret_guard_blocks_secrets_even_when_requested_by_ai_or_inside_directory() {
    let project = build_sample_project();
    let reply = concat!(
        "=== REQUEST FILES ===\n",
        ".env\n",
        "crates/core/.env.production\n",
        "keys/id_rsa\n",
        "assets/logo.png\n",
        "crates/core/\n",
        "=== END REQUEST ===\n"
    );

    let res = ContextRequestResolver::resolve_for_project(&project, reply);
    assert_eq!(res.blocked_secrets.len(), 3);
    assert_eq!(res.skipped_non_packable, vec!["assets/logo.png".to_owned()]);

    let paths = res.matched_rel_paths();
    assert!(paths.contains(&"crates/core/src/lib.rs"));
    assert!(paths.contains(&"crates/core/src/packing/services/pack_service.rs"));
    assert!(paths.contains(&"crates/core/src/packing/mod.rs"));
    assert!(!paths.contains(&"crates/core_utils/src/lib.rs"));
    assert!(!paths.contains(&"crates/core/.env.production"));
}

#[test]
fn ambiguous_short_names_are_reported_instead_of_silently_guessing() {
    let project = build_sample_project();
    let markdown_reply = concat!(
        "Пожалуйста, скиньте:\n",
        "- `mod.rs` — оба модуля\n",
        "- `src/non_existent.rs`\n",
        "1. `Cargo.toml` (корневой манифест)\n"
    );

    let res = ContextRequestResolver::resolve_for_project(&project, markdown_reply);
    assert_eq!(res.matched_rel_paths(), vec!["Cargo.toml"]);
    assert_eq!(res.not_found, vec!["src/non_existent.rs".to_owned()]);
    assert_eq!(res.ambiguous.len(), 1);
    assert_eq!(res.ambiguous[0].raw_query, "mod.rs");
    assert_eq!(
        res.ambiguous[0].candidates,
        vec!["crates/core/src/packing/mod.rs".to_owned(), "crates/ui/src/mod.rs".to_owned()]
    );
}

#[test]
fn empty_canonical_block_and_hallucinations_never_wipe_existing_selection() {
    let mut project = build_sample_project();
    let initial_selected = project.selected_files_count();
    assert!(initial_selected > 0);

    let empty_block =
        "Пришлите пожалуйста Cargo.toml:\n=== REQUEST FILES ===\n=== END REQUEST ===\n";
    let empty_res = ContextRequestResolver::resolve_for_project(&project, empty_block);
    assert!(empty_res.is_empty());

    let applied_empty = ContextRequestResolver::apply_resolution_to_project(
        &mut project,
        &empty_res,
        RequestSelectionStrategy::ReplaceSelection,
        &[],
    );
    assert_eq!(applied_empty, 0);
    assert_eq!(project.selected_files_count(), initial_selected);

    let hallucinated = "=== REQUEST FILES ===\nsrc/ghost_a.rs\nsrc/ghost_b.rs\n=== END REQUEST ===";
    let ghost_res = ContextRequestResolver::resolve_for_project(&project, hallucinated);
    assert!(ghost_res.matched.is_empty());
    assert_eq!(ghost_res.not_found.len(), 2);

    let applied_ghost = ContextRequestResolver::apply_resolution_to_project(
        &mut project,
        &ghost_res,
        RequestSelectionStrategy::ReplaceSelection,
        &[],
    );
    assert_eq!(applied_ghost, 0);
    assert_eq!(project.selected_files_count(), initial_selected);
}

fn custom_xml_extractor(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split("<file>").skip(1) {
        if let Some((path, _)) = part.split_once("</file>") {
            out.push(path.trim().to_owned());
        }
    }
    out
}

#[test]
fn replace_vs_add_strategy_and_truncated_canonical_block_and_custom_extractor() {
    let mut project = build_sample_project();
    let truncated = "=== REQUEST FILES ===\nCargo.toml\nJustfile";
    let res = ContextRequestResolver::resolve_for_project(&project, truncated);
    assert_eq!(res.matched_rel_paths(), vec!["Cargo.toml", "Justfile"]);

    let applied = ContextRequestResolver::apply_resolution_to_project(
        &mut project,
        &res,
        RequestSelectionStrategy::ReplaceSelection,
        &["crates/ui/src/mod.rs".to_owned()],
    );
    assert_eq!(applied, 3);
    assert_eq!(project.selected_files_count(), 3);

    let add_res =
        ContextRequestResolver::resolve_for_project(&project, "Нужен crates/core/src/lib.rs");
    let added = ContextRequestResolver::apply_resolution_to_project(
        &mut project,
        &add_res,
        RequestSelectionStrategy::AddToSelection,
        &[],
    );
    assert_eq!(added, 1);
    assert_eq!(project.selected_files_count(), 4);

    let chain: [RequestPathExtractorFn; 1] = [custom_xml_extractor];
    let custom_res = ContextRequestResolver::resolve_for_project_with_chain(
        &project,
        "<file>Cargo.toml</file><file>.env</file>",
        &chain,
    );
    assert_eq!(custom_res.matched_rel_paths(), vec!["Cargo.toml"]);
    assert_eq!(custom_res.blocked_secrets.len(), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn prop_resolver_never_panics_never_selects_secrets_and_matches_are_project_subset(
        noise in ".*",
        extra_paths in prop::collection::vec(
            prop_oneof![
                Just("Cargo.toml".to_owned()),
                Just("crates/core/src/lib.rs:10-20".to_owned()),
                Just(".env".to_owned()),
                Just("keys/id_rsa".to_owned()),
                Just("../../etc/passwd".to_owned()),
                Just("C:\\Windows\\win.ini".to_owned()),
                Just("assets/logo.png".to_owned()),
                Just("mod.rs".to_owned()),
                Just("https://example.com/Cargo.toml".to_owned()),
            ],
            0..8
        )
    ) {
        let project = build_sample_project();
        let mut raw = String::new();
        raw.push_str(&noise);
        raw.push('\n');
        for p in &extra_paths {
            raw.push_str("- ");
            raw.push_str(p);
            raw.push('\n');
        }

        let res = ContextRequestResolver::resolve_for_project(&project, &raw);
        for item in &res.matched {
            let found = project.entries().iter().find(|e| e.rel_path == item.rel_path);
            prop_assert!(found.is_some());
            let entry = found.unwrap();
            prop_assert_ne!(entry.kind, FileKind::Secret);
            prop_assert_ne!(entry.kind, FileKind::Binary);
        }
    }
}
