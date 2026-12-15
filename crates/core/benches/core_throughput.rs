#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)]

use std::path::PathBuf;

use core::packing::aggregates::file_entry::FileEntry;
use core::packing::aggregates::project::Project;
use core::packing::services::chunker::Chunker;
use core::packing::services::secret_guard::SecretGuard;
use core::packing::services::template_engine::TemplateEngine;
use core::preset::models::preset::Preset;
use core::preset::models::template::{OutputTemplate, PackContentMode, SystemPromptMode};
use core::shared_kernel::fs::file_kind::FileKind;
use core::shared_kernel::fs::line_ending::LineEnding;
use core::system::ports::hotkey::HotkeyShortcut;
use core::system::ports::updater::{
    ReleaseManifest, SemanticVersion, UpdateChannel, select_best_release,
};
use divan::counter::{BytesCount, ItemsCount};
use divan::{AllocProfiler, Bencher};

#[global_allocator]
static ALLOC: AllocProfiler = AllocProfiler::system();

fn main() {
    divan::main();
}

fn generate_files_4mb() -> Vec<(String, String)> {
    let chunk =
        "pub fn compute(v: u64) -> u64 { // inline comment\n    v.rotate_left(7)\n}\n".repeat(58);
    (0..1_000)
        .map(|i| (format!("crates/mod_{}/src/service_{i}.rs", i % 20), chunk.clone()))
        .collect()
}

#[divan::bench(
    args = ["prompts_only", "tree_only", "full", "full_minify", "full_normalize_lf"],
    sample_count = 30
)]
fn bench_1_template_engine_modes_4mb(bencher: Bencher, mode: &str) {
    let files = generate_files_4mb();
    let mut tpl = OutputTemplate::canonical();
    tpl.system_prompt_preset = SystemPromptMode::SearchReplacePatch;
    let (minify, normalize_lf) = match mode {
        "prompts_only" => {
            tpl.pack_content_mode = PackContentMode::PromptsOnly;
            (false, false)
        }
        "tree_only" => {
            tpl.pack_content_mode = PackContentMode::TreeOnly;
            (false, false)
        }
        "full_minify" => (true, false),
        "full_normalize_lf" => (false, true),
        _ => (false, false),
    };
    let cap = TemplateEngine::calculate_exact_capacity(&files, &tpl, true);

    bencher.counter(BytesCount::new(cap.max(1))).bench_local(|| {
        let out = TemplateEngine::format_files_preallocated(
            divan::black_box(&files),
            &tpl,
            true,
            minify,
            normalize_lf,
        );
        assert!(!out.is_empty());
        divan::black_box(out)
    });
}

#[divan::bench(args = [0, 524_288, 1_048_576, 2_097_152], sample_count = 25)]
fn bench_2_chunker_splitting_4mb(bencher: Bencher, limit_bytes: usize) {
    let files = generate_files_4mb();
    let tpl =
        OutputTemplate::canonical().with_max_chunk_bytes((limit_bytes > 0).then_some(limit_bytes));
    let total_bytes = TemplateEngine::calculate_exact_capacity(&files, &tpl, true);

    bencher.counter(BytesCount::new(total_bytes)).bench_local(|| {
        let chunks = Chunker::pack_into_chunks(divan::black_box(&files), &tpl, false, false);
        assert!(!chunks.is_empty());
        divan::black_box(chunks)
    });
}

#[divan::bench(sample_count = 60)]
fn bench_3_secret_guard_path_and_content_10k(bencher: Bencher) {
    let paths: Vec<String> = (0..10_000)
        .map(|i| match i % 25 {
            0 => format!("deploy/env_{i}/.env.production"),
            1 => format!("keys/id_rsa_{i}"),
            _ => format!("crates/core/src/mod_{}/file_{i}.rs", i % 16),
        })
        .collect();
    let sample_code = "pub fn safe_fn() -> u32 { 42 }\n".repeat(40);
    let sample_key = "header\n-----BEGIN OPENSSH PRIVATE KEY-----\nAAAAB3Nza\n";

    bencher.counter(ItemsCount::new(paths.len())).bench_local(|| {
        let mut blocked = 0_usize;
        for p in divan::black_box(&paths) {
            if SecretGuard::inspect_path(p).is_some() {
                blocked += 1;
            }
        }
        assert_eq!(blocked, 800);
        assert!(SecretGuard::inspect_content_prefix(divan::black_box(&sample_code)).is_none());
        assert!(SecretGuard::inspect_content_prefix(divan::black_box(sample_key)).is_some());
        divan::black_box(blocked)
    });
}

#[divan::bench(sample_count = 40)]
fn bench_4_project_aggregate_50k_selection_ops(bencher: Bencher) {
    let entries: Vec<FileEntry> = (0..50_000)
        .map(|i| {
            FileEntry::new(
                format!("crates/crate_{:02}/src/file_{i:05}.rs", i % 25),
                2048,
                FileKind::SourceCode,
            )
        })
        .collect();
    let mut project =
        Project::new(PathBuf::from("/workspace"), entries, Preset::default(), Vec::new());

    bencher.counter(ItemsCount::new(50_000_usize)).bench_local(|| {
        let off = project.set_directory_selected("crates/crate_10", false);
        let on = project.set_directory_selected("crates/crate_10", true);
        let toggled = project.set_file_selected("crates/crate_10/src/file_00010.rs", false);
        let restored = project.set_file_selected("crates/crate_10/src/file_00010.rs", true);
        assert_eq!(off, 2_000);
        assert_eq!(on, 2_000);
        assert!(toggled && restored);
        divan::black_box(project.estimated_pack_capacity_bytes())
    });
}

#[divan::bench(args = ["lf", "crlf", "mixed"], sample_count = 60)]
fn bench_5_line_ending_and_syntax_profile_detection(bencher: Bencher, kind: &str) {
    let text = match kind {
        "crlf" => "fn a() {}\r\n".repeat(4_096),
        "mixed" => format!("{}\n", "fn a() {}\r\n".repeat(2_048)),
        _ => "fn a() {}\n".repeat(4_096),
    };
    let sample_paths = [
        "src/main.rs",
        "scripts/build.py",
        "web/App.tsx",
        "Cargo.toml",
        "assets/icon.png",
        "README.md",
    ];

    bencher.counter(BytesCount::new(text.len())).bench_local(|| {
        let ending = LineEnding::detect(divan::black_box(&text));
        let mut profiles = 0_usize;
        for p in sample_paths {
            let prof = FileKind::syntax_profile_for_path(divan::black_box(p));
            if prof.file_kind.is_packable_by_default() {
                profiles += 1;
            }
        }
        assert_eq!(profiles, 5);
        divan::black_box((ending, profiles))
    });
}

#[divan::bench(sample_count = 60)]
fn bench_6_hotkey_and_semver_release_selection(bencher: Bencher) {
    let manifests: Vec<ReleaseManifest> = (1..=30_u32)
        .map(|patch| {
            let ver = SemanticVersion::parse(&format!("v0.2.{patch}")).unwrap();
            ReleaseManifest {
                version: ver,
                channel: ver.channel(),
                published_at: String::new(),
                changelog: String::new(),
                artifacts: Vec::new(),
            }
        })
        .collect();
    let current = SemanticVersion::new(0, 2, 0);

    bencher.counter(ItemsCount::new(1_000_usize)).bench_local(|| {
        let mut hits = 0_usize;
        for _ in 0..1_000 {
            if HotkeyShortcut::parse(divan::black_box("Ctrl+Shift+C")).is_ok()
                && select_best_release(
                    divan::black_box(&manifests),
                    &current,
                    UpdateChannel::Stable,
                )
                .is_some()
            {
                hits += 1;
            }
        }
        assert_eq!(hits, 1_000);
        divan::black_box(hits)
    });
}
