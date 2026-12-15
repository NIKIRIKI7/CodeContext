#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)]

use std::fmt::Write as _;
use std::fs;

use core::preset::models::preset::Preset;
use core::preset::models::template::{PackContentMode, SystemPromptMode};
use core::shared_kernel::execution::cancel_token::CancelToken;
use di::AppContainer;
use divan::counter::{BytesCount, ItemsCount};
use divan::{AllocProfiler, Bencher};
use tempfile::TempDir;

#[global_allocator]
static ALLOC: AllocProfiler = AllocProfiler::system();

fn main() {
    divan::main();
}

fn generate_ai_patch_response(file_count: usize) -> String {
    let mut out = String::with_capacity(file_count * 256);
    out.push_str("Вот правки для вашего проекта:\n\n```text\n");
    for i in 0..file_count {
        let _ = writeln!(out, "{}src/mod_{i}.rs ===", concat!("=== ", "FILE: "));
        out.push_str("pub fn run(x: u32) -> u32 {\n    x.wrapping_add(1)\n}\n");
        out.push_str(concat!("=== ", "END FILE ===\n\n"));
    }
    out.push_str("```\n");
    out
}

#[divan::bench(sample_count = 50)]
fn bench_1_container_for_testing_wiring(bencher: Bencher) {
    let temp = TempDir::new().unwrap();
    let cfg_path = temp.path().join("global/config.json");

    bencher.counter(ItemsCount::new(1_usize)).bench_local(|| {
        let container = AppContainer::for_testing(divan::black_box(cfg_path.clone()));
        divan::black_box(container)
    });
}

#[divan::bench(sample_count = 30)]
fn bench_2_di_autofix_and_parse_plan_150_files(bencher: Bencher) {
    let temp = TempDir::new().unwrap();
    let cfg_path = temp.path().join("global/config.json");
    let container = AppContainer::for_testing(cfg_path);
    let payload = generate_ai_patch_response(150);

    bencher.counter(BytesCount::new(payload.len())).bench_local(|| {
        let (fixed, stripped, _) =
            container.autofix_response_for_project(divan::black_box(&payload), None);
        assert!(stripped);
        let parsed = container.parse_and_validate_for_project(&fixed, None);
        assert_eq!(parsed.len(), 150);
        divan::black_box(parsed)
    });
}

#[divan::bench(args = ["prompts_only", "tree_only", "full"], sample_count = 25)]
fn bench_3_di_pack_service_modes_in_memory_1mb(bencher: Bencher, mode: &str) {
    let temp = TempDir::new().unwrap();
    let cfg_path = temp.path().join("global/config.json");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).unwrap();
    let body = "pub fn step(v: u64) -> u64 { v.wrapping_mul(31) }\n".repeat(80);
    for i in 0..250 {
        fs::write(root.join(format!("src/file_{i}.rs")), &body).unwrap();
    }

    let container = AppContainer::for_testing(cfg_path);
    let token = CancelToken::new();
    let mut preset = Preset::default_code_preset();
    preset.template.system_prompt_preset = SystemPromptMode::SearchReplacePatch;
    preset.template.pack_content_mode = match mode {
        "prompts_only" => PackContentMode::PromptsOnly,
        "tree_only" => PackContentMode::TreeOnly,
        _ => PackContentMode::Full,
    };

    let project =
        container.pack_service().index_project(&root, preset.clone(), false, &token).unwrap();
    let hydrated = container.pack_service().hydrate_selectable_files(&project, &token).unwrap();

    bencher.counter(ItemsCount::new(250_usize)).bench_local(|| {
        let res = container.pack_service().pack_from_hydrated_cache(
            divan::black_box(&project),
            &preset,
            divan::black_box(&hydrated),
            0,
            &[],
        );
        assert!(!res.primary_text().is_empty());
        divan::black_box(res.total_bytes)
    });
}

#[divan::bench(sample_count = 60)]
fn bench_4_di_regex_validation_cached_1k(bencher: Bencher) {
    let patterns = [
        "^crates/(core|scanner)/src/.*\\.rs$",
        "(^|/)tests?/",
        "(generated|[.]gen[.])",
        "^invalid/(unclosed",
    ];

    bencher.counter(ItemsCount::new(1_000_usize)).bench_local(|| {
        let mut valid = 0_usize;
        for i in 0..1_000 {
            let pat = patterns[i % patterns.len()];
            if AppContainer::is_valid_regex(divan::black_box(pat), true) {
                valid += 1;
            }
        }
        assert_eq!(valid, 750);
        divan::black_box(valid)
    });
}
