//! Комплексные интеграционные и property-based (`proptest`) тесты `crates/ui`.
//!
//! Аллокационный (`dhat`) тест живёт отдельно в `tests/ui_allocations.rs`: `dhat::Alloc`
//! собирает статистику по процессу, поэтому он не должен делить бинарь с другими тестами.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::wildcard_imports,
    clippy::indexing_slicing
)]

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use core::packing::aggregates::file_entry::FileEntry;
use core::packing::aggregates::project::Project;
use core::packing::ports::clipboard::ClipboardPort as _;
use core::preset::models::preset::{FolderOverrideMode, PROJECT_CONFIG_FILE_NAME, Preset};
use core::preset::models::resolution::{EditionProfile, FeatureFlag, UiChromeSetting};
use core::preset::models::template::SystemPromptMode;
use core::shared_kernel::fs::file_kind::FileKind;
use core::system::ports::ipc::IpcCommand;
use di::AppContainer;
use proptest::prelude::*;
use tempfile::TempDir;
use ui::features::change_applier::state::ChangeApplierState;
use ui::features::context_packer::components::file_tree::{
    FlatTreeProjection, MAX_VISIBLE_FILTER_CHIPS, QuickFilterChipKind, TriState,
};
use ui::features::context_packer::components::rules_editor::RuleToggleKind;
use ui::features::context_packer::state::ContextPackerState;
use ui::features::main_window::state::{MainWindowState, WorkspaceTab};
use ui::features::settings_modal::state::SettingsModalState;
use ui::locale::AppLocale;
use ui::shared::containers::virtual_text::VirtualTextBuffer;
use ui::shared::primitives::warning_banner::BannerSeverity;

#[test]
fn scenario_a2_directory_checkbox_toggle_updates_tristate_and_live_preview_without_disk_io() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let root = temp.path().join("workspace");
    fs::create_dir_all(root.join("crates/core/src")).unwrap();
    fs::create_dir_all(root.join("crates/ui/src")).unwrap();

    fs::write(root.join("crates/core/src/lib.rs"), "pub fn core_logic() -> u32 { 42 }\n").unwrap();
    fs::write(root.join("crates/ui/src/view.rs"), "pub fn render_ui() {}\n").unwrap();
    fs::write(root.join("crates/ui/src/state.rs"), "pub struct UiState;\n").unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut state = ContextPackerState::new(container.clone(), Some(root.clone()));

    assert_eq!(state.tree_projection().selected_files(), 3);
    assert!(state.preview_buffer().as_str().contains("crates/ui/src/view.rs"));

    fs::remove_dir_all(root.join("crates/ui")).unwrap();

    let t0 = Instant::now();
    let changed = state.toggle_tree_node_checkbox("crates/ui", true);
    let elapsed = t0.elapsed();

    assert_eq!(changed, 2);
    assert!(
        elapsed.as_millis() < 16,
        "Пересчёт чекбокса директории превысил SLA 16 мс: {} мс",
        elapsed.as_millis()
    );
    assert_eq!(state.tree_projection().selected_files(), 1);
    assert!(!state.preview_buffer().as_str().contains("crates/ui/src/view.rs"));
    assert!(state.preview_buffer().as_str().contains("crates/core/src/lib.rs"));

    let crates_node = state
        .tree_projection()
        .visible_nodes()
        .iter()
        .find(|n| n.path == "crates" && n.is_dir())
        .unwrap();
    assert_eq!(crates_node.check_state, TriState::Indeterminate);

    let ui_node = state
        .tree_projection()
        .visible_nodes()
        .iter()
        .find(|n| n.path == "crates/ui" && n.is_dir())
        .unwrap();
    assert_eq!(ui_node.check_state, TriState::Unchecked);

    let copied_bytes = state.copy_active_chunk_to_clipboard().unwrap();
    assert!(copied_bytes > 0);
    assert!(state.ui_status().copied_recently);
    let clip_text = container.clipboard().read_text().unwrap();
    assert!(clip_text.contains("pub fn core_logic()"));
    assert!(!clip_text.contains("render_ui"));
}

#[test]
fn interactive_search_master_checkbox_and_modals_work_ergonomically() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let root = temp.path().join("workspace");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/alpha.rs"), "pub fn alpha() {}\n").unwrap();
    fs::write(root.join("src/beta.rs"), "pub fn beta() {}\n").unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut packer = ContextPackerState::new(container, Some(root));

    assert_eq!(packer.tree_projection().master_check_state(), TriState::Checked);
    packer.toggle_select_all_files();
    assert_eq!(packer.tree_projection().master_check_state(), TriState::Unchecked);
    packer.toggle_select_all_files();
    assert_eq!(packer.tree_projection().master_check_state(), TriState::Checked);

    for ch in "alpha".chars() {
        packer.append_search_char(ch);
    }
    assert_eq!(packer.search_query(), "alpha");
    assert!(packer.tree_projection().visible_nodes().iter().any(|n| n.display_name == "alpha.rs"));
    assert!(!packer.tree_projection().visible_nodes().iter().any(|n| n.display_name == "beta.rs"));

    packer.clear_search_query();
    assert_eq!(packer.search_query(), "");
    assert!(!packer.ui_status().search_focused);

    assert!(packer.move_tree_focus_down());
    assert_eq!(packer.focused_tree_index(), Some(0));
    assert!(packer.move_tree_focus_down());
    assert_eq!(packer.focused_tree_index(), Some(1));
    assert!(packer.activate_focused_tree_node());
    let beta_line = packer.jump_to_file_in_preview("src/beta.rs");
    assert!(beta_line.is_some());
    assert_eq!(packer.take_pending_preview_scroll(), beta_line);

    // Пилюли быстрых фильтров скрыты по умолчанию и открываются только по кнопке `[.*]`
    assert!(!packer.ui_status().regex_filter_open);
    packer.toggle_regex_filter_panel();
    assert!(packer.ui_status().regex_filter_open);
    let chips = packer.build_quick_filter_chips();
    assert_eq!(chips.len(), 4);
    const { assert!(MAX_VISIBLE_FILTER_CHIPS <= 5) };
    packer.toggle_quick_filter_chip(&QuickFilterChipKind::Extension("rs".to_owned()));
    assert_eq!(packer.effective_preset().filters.include_extensions, vec!["rs".to_owned()]);
    packer.toggle_quick_filter_chip(&QuickFilterChipKind::Extension("rs".to_owned()));
    assert_eq!(packer.effective_preset().filters.include_extensions.len(), 0);

    let initial_tpl_count = packer.effective_preset().filters.regex_templates.len();
    for ch in "^src/alpha\\.rs$".chars() {
        packer.append_regex_char(ch);
    }
    for ch in "Только Alpha".chars() {
        packer.append_regex_name_char(ch);
    }
    assert!(packer.submit_manual_regex_template());
    assert_eq!(packer.effective_preset().filters.regex_templates.len(), initial_tpl_count + 1);
    assert!(packer.delete_regex_template(initial_tpl_count));
    assert_eq!(packer.effective_preset().filters.regex_templates.len(), initial_tpl_count);

    assert_eq!(AppLocale::Ru.labels().app_title, "CodeContext");
    assert_eq!(AppLocale::En.labels().app_title, "CodeContext");
    assert_eq!(AppLocale::Ru.labels().btn_copy_context, "Копировать");
    assert_eq!(AppLocale::En.labels().btn_copy_context, "Copy");

    packer.select_system_prompt_mode(SystemPromptMode::SearchReplacePatch);
    assert!(packer.preview_buffer().as_str().contains("<<<<<<< SEARCH"));
    packer.select_system_prompt_mode(SystemPromptMode::None);
    assert!(!packer.preview_buffer().as_str().contains("<<<<<<< SEARCH"));

    packer.toggle_filters_popover();
    assert!(packer.ui_status().filters_popover_open);

    let mut main_win = MainWindowState::new();
    main_win.toggle_project_meta();
    assert!(main_win.is_project_meta_open());
    main_win.toggle_settings();
    assert!(main_win.is_settings_open());
    assert!(!main_win.is_project_meta_open());
    main_win.set_active_tab(WorkspaceTab::ChangeApplier);
    assert_eq!(main_win.active_tab(), WorkspaceTab::ChangeApplier);
    assert!(!main_win.is_logs_dock_open());
    main_win.toggle_logs_dock();
    assert!(main_win.is_logs_dock_open());
    main_win.open_or_toggle_dock_tab(
        ui::features::main_window::components::diagnostics_dock::DockToolTab::Terminal,
    );
    assert_eq!(
        main_win.dock_active_tab(),
        ui::features::main_window::components::diagnostics_dock::DockToolTab::Terminal
    );
}

#[test]
fn vscode_explorer_crud_and_inplace_line_editing_work() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let root = temp.path().join("workspace");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/alpha.rs"), "pub fn alpha() {}\n").unwrap();
    fs::write(root.join("src/beta.rs"), "pub fn beta() {}\n").unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut packer = ContextPackerState::new(container, Some(root));

    // VS Code inline rename edits only local filename while preserving parent directory
    packer.start_renaming_path("src/alpha.rs");
    assert_eq!(packer.renaming_path(), Some(&("src/alpha.rs".to_owned(), "alpha.rs".to_owned())));
    for _ in 0.."alpha.rs".len() {
        packer.pop_rename_char();
    }
    for ch in "alpha_renamed.rs".chars() {
        packer.append_rename_char(ch);
    }
    packer.commit_rename_on_disk().unwrap();
    assert!(
        packer
            .tree_projection()
            .visible_nodes()
            .iter()
            .any(|n| n.display_name == "alpha_renamed.rs")
    );

    // Transactional delete creates a backup that can be undone via Ctrl+Z
    packer.delete_path_on_disk("src/alpha_renamed.rs").unwrap();
    assert!(
        !packer
            .tree_projection()
            .visible_nodes()
            .iter()
            .any(|n| n.display_name == "alpha_renamed.rs")
    );

    // VS Code Explorer CRUD: create folder and create file inside it, then rename the folder
    packer.start_creating_entry(
        "src",
        ui::features::context_packer::components::file_tree::CreateEntryKind::Folder,
    );
    for ch in "new_domain".chars() {
        packer.append_creating_char(ch);
    }
    let created_folder = packer.commit_creating_entry_on_disk().unwrap();
    assert_eq!(created_folder, "src/new_domain");
    assert!(
        packer
            .tree_projection()
            .visible_nodes()
            .iter()
            .any(|n| n.is_dir() && n.path == "src/new_domain")
    );

    packer.start_creating_entry(
        "src/new_domain",
        ui::features::context_packer::components::file_tree::CreateEntryKind::File,
    );
    for ch in "entity.rs".chars() {
        packer.append_creating_char(ch);
    }
    let created_file = packer.commit_creating_entry_on_disk().unwrap();
    assert_eq!(created_file, "src/new_domain/entity.rs");
    assert!(
        packer
            .tree_projection()
            .visible_nodes()
            .iter()
            .any(|n| !n.is_dir() && n.path == "src/new_domain/entity.rs")
    );

    // In-place line editing in VirtualTextView with vertical arrow navigation
    packer.start_editing_preview_line(0);
    assert!(packer.editing_preview_line().is_some());
    packer.move_preview_line_edit(1);
    assert_eq!(packer.editing_preview_line().map(|(i, _)| i), Some(1));
    packer.cancel_editing_preview_line();
}

#[test]
fn scenario_a3_untrusted_project_config_raises_security_banner_and_blocks_secrets() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let root = temp.path().join("malicious_repo");
    fs::create_dir_all(root.join("src")).unwrap();

    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join(".env.production"), "SECRET_KEY=super_secret_123\n").unwrap();
    fs::write(
        root.join(PROJECT_CONFIG_FILE_NAME),
        r#"{
            "schema_version": 1,
            "include_globs": ["src/**", ".env.production"],
            "explicitly_allowed_secrets": [".env.production"]
        }"#,
    )
    .unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut state = ContextPackerState::new(container.clone(), Some(root.clone()));

    let banners = state.active_banner_items();
    assert!(
        banners.iter().any(|b| b.severity == BannerSeverity::SecurityCritical),
        "Ожидался критический баннер безопасности для Сценария A3"
    );

    assert!(!state.preview_buffer().as_str().contains("super_secret_123"));

    state.toggle_secret_unlock_in_session(".env.production");
    assert!(state.preview_buffer().as_str().contains("super_secret_123"));

    state.save_current_preset_to_project().unwrap();
    let saved_ctxpack = fs::read_to_string(root.join(PROJECT_CONFIG_FILE_NAME)).unwrap();
    assert!(!saved_ctxpack.contains("explicitly_allowed_secrets"));

    let reloaded_state = ContextPackerState::new(container, Some(root));
    assert!(!reloaded_state.preview_buffer().as_str().contains("super_secret_123"));
}

#[test]
fn folders_first_sorting_empty_folders_hidden_and_transit_ancestors_collapsed() {
    let entries = vec![
        FileEntry::new("crates/core/src/z_root_file.rs".to_owned(), 100, FileKind::SourceCode),
        FileEntry::new(
            "crates/core/src/applying/apply_service.rs".to_owned(),
            200,
            FileKind::SourceCode,
        ),
    ];
    let mut preset = Preset::default();
    preset.folder_filters.folder_overrides.insert("crates".to_owned(), FolderOverrideMode::Exclude);
    preset
        .folder_filters
        .folder_overrides
        .insert("crates/core/src".to_owned(), FolderOverrideMode::Include);

    let project = Project::new(PathBuf::from("/workspace"), entries, preset, Vec::new());
    let proj = FlatTreeProjection::build(&project, &HashSet::new(), "");
    let nodes = proj.visible_nodes();

    assert_eq!(nodes.len(), 4);
    assert_eq!(nodes[0].path, "crates/core/src");
    assert_eq!(nodes[0].display_name, "crates/core/src");
    assert_eq!(nodes[0].depth, 0);
    assert_eq!(nodes[1].path, "crates/core/src/applying");
    assert_eq!(nodes[1].depth, 1);
    assert_eq!(nodes[2].path, "crates/core/src/applying/apply_service.rs");
    assert_eq!(nodes[3].path, "crates/core/src/z_root_file.rs");
}

#[test]
fn rule_toggles_and_chunk_switching_update_preview_in_memory() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("src")).unwrap();

    let payload = "pub fn a() {\r\n    let x = 1;\r\n\r\n}\r\n".repeat(120);
    fs::write(root.join("src/a.rs"), &payload).unwrap();
    fs::write(root.join("src/b.rs"), &payload).unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut state = ContextPackerState::new(container, Some(root));

    state.toggle_rule(RuleToggleKind::IncludeFileTree);
    assert!(state.preview_buffer().as_str().starts_with(concat!("=== ", "PROJECT TREE ===")));

    state.set_max_chunk_bytes(Some(4_096));
    assert!(state.pack_result().unwrap().chunks.len() >= 2);

    state.select_chunk(1);
    assert_eq!(state.active_chunk_index(), 1);
    assert!(state.preview_buffer().as_str().contains(concat!("=== ", "FILE: src/b.rs ===")));
}

#[test]
fn external_ipc_command_switches_project_in_packer_and_applier() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let proj_a = temp.path().join("project_a");
    let proj_b = temp.path().join("project_b");
    fs::create_dir_all(proj_a.join("src")).unwrap();
    fs::create_dir_all(proj_b.join("src")).unwrap();
    fs::write(proj_a.join("src/a.rs"), "pub fn from_a() {}\n").unwrap();
    fs::write(proj_b.join("src/b.rs"), "pub fn from_b() {}\n").unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut main_state = MainWindowState::new();
    let mut packer = ContextPackerState::new(container.clone(), Some(proj_a.clone()));
    let mut applier = ChangeApplierState::new(container.clone(), Some(proj_a));

    assert!(packer.preview_buffer().as_str().contains("from_a"));

    container
        .ipc()
        .push_simulated_command(IpcCommand::OpenProjectAndFocus { project_root: proj_b.clone() });

    let processed = main_state.poll_system_events(&container, &mut packer, &mut applier, false);
    assert_eq!(processed, 1);
    assert_eq!(packer.project_root(), Some(proj_b.as_path()));
    assert_eq!(applier.project_root(), Some(proj_b.as_path()));
    assert!(packer.preview_buffer().as_str().contains("from_b"));
}

#[test]
fn global_hotkey_activation_auto_reads_and_deduplicates_clipboard_on_apply_tab() {
    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn old() {}\n").unwrap();

    let container = AppContainer::for_testing(global_cfg);
    let mut settings = SettingsModalState::new(container.clone());
    assert!(settings.hotkey_status().is_active());
    settings.toggle_auto_read_clipboard().unwrap();
    assert!(settings.global_config().auto_read_clipboard_on_apply);

    let rebind_st = settings.cycle_hotkey_preset().unwrap();
    assert!(rebind_st.is_active());

    // Edition profiles (Full / Lite / Custom), FeatureFlags, and Zed-style live JSON editor
    settings.select_edition_profile(EditionProfile::Lite).unwrap();
    assert_eq!(settings.global_config().edition, EditionProfile::Lite);
    assert!(settings.global_config().features.enable_change_applier);
    assert!(!settings.global_config().features.enable_terminal_runner);
    assert!(settings.global_config().ui_chrome.workspace.show_activity_rail);

    settings.toggle_feature_flag(FeatureFlag::TerminalRunner).unwrap();
    assert_eq!(settings.global_config().edition, EditionProfile::Custom);
    assert!(settings.global_config().features.enable_terminal_runner);

    settings.toggle_ui_chrome(UiChromeSetting::OptionsFooter).unwrap();
    assert!(!settings.global_config().ui_chrome.workspace.show_options_footer);

    settings.select_edition_profile(EditionProfile::Full).unwrap();
    assert!(settings.global_config().ui_chrome.workspace.show_options_footer);

    settings.toggle_json_editor_mode();
    assert!(settings.is_json_editor_mode());
    assert!(settings.json_buffer().line_count() > 5);
    settings.start_editing_json_line(0);
    settings.commit_json_line_edit();
    assert!(settings.json_error().is_none());
    settings.toggle_json_editor_mode();

    let mut main_state = MainWindowState::new();
    main_state.set_active_tab(WorkspaceTab::ChangeApplier);
    let mut packer = ContextPackerState::new(container.clone(), Some(root.clone()));
    let mut applier = ChangeApplierState::new(container.clone(), Some(root));

    let ai_stream = concat!(
        "=== ",
        "FILE: src/lib.rs ===\n",
        "pub fn updated_via_hotkey() {}\n",
        "=== ",
        "END FILE ===\n",
        "=== ",
        "FILE: src/second.rs ===\n",
        "pub fn second() {}\n",
        "=== ",
        "END FILE ===\n"
    );
    container.clipboard().copy_text(ai_stream).unwrap();

    container.hotkey().simulate_trigger();
    let events = main_state.poll_system_events(&container, &mut packer, &mut applier, true);
    assert_eq!(events, 1);
    assert_eq!(applier.parsed_files().len(), 2);

    applier.select_parsed_file(1);
    assert_eq!(applier.selected_file_index(), 1);

    container.hotkey().simulate_trigger();
    let events_second = main_state.poll_system_events(&container, &mut packer, &mut applier, true);
    assert_eq!(events_second, 1);
    assert_eq!(applier.selected_file_index(), 1);
}

#[test]
fn updater_ui_state_tracks_active_progress_and_error_clearing() {
    use core::system::ports::updater::{
        UpdateChannel, UpdateProgress, UpdateProgressPhase, UpdateStage,
    };

    let temp = TempDir::new().unwrap();
    let global_cfg = temp.path().join("global/config.json");
    let container = AppContainer::for_testing(global_cfg);
    let mut settings = SettingsModalState::new(container.clone());

    assert_eq!(settings.update_progress().phase, UpdateProgressPhase::Idle);
    assert!(!settings.is_update_busy());
    assert!(settings.update_error().is_none());

    settings.begin_update_operation();
    assert_eq!(settings.update_progress().phase, UpdateProgressPhase::Checking);
    assert!(settings.is_update_busy());

    settings.record_update_error("network timeout".to_owned());
    assert_eq!(settings.update_error(), Some("network timeout"));
    settings.record_update_error(String::new());
    assert!(settings.update_error().is_none());

    settings.record_update_error("checksum mismatch".to_owned());
    settings.clear_update_error();
    assert!(settings.update_error().is_none());

    settings.select_update_channel(UpdateChannel::Beta).unwrap();
    assert_eq!(settings.update_channel(), UpdateChannel::Beta);
    assert_eq!(settings.update_stage(), &UpdateStage::Idle);

    // In-memory updater with no releases reports up-to-date and clears busy state.
    let checked = settings.check_for_updates().unwrap();
    assert!(matches!(checked, UpdateStage::UpToDate { .. }));
    assert_eq!(settings.update_progress().phase, UpdateProgressPhase::Succeeded);
    assert!(!settings.is_update_busy());

    // Empty simulated release list produces a non-failing progress reset when polling.
    settings.record_update_error("stale failure".to_owned());
    assert!(!settings.poll_update_progress());
    settings.sync_from_container();
    assert_eq!(settings.update_progress(), &UpdateProgress::new(UpdateProgressPhase::Succeeded));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn prop_virtual_text_buffer_never_panics_on_arbitrary_utf8_and_clamping(
        random_text in ".*",
        clamp_limit in 16_usize..256_usize,
        query_row in 0_usize..120_usize,
    ) {
        let buf = VirtualTextBuffer::new(random_text).with_max_display_line_bytes(clamp_limit);
        let total = buf.line_count();
        for idx in 0..total {
            let (slice, is_clamped) = buf.display_line(idx);
            prop_assert!(slice.len() <= clamp_limit);
            if !is_clamped {
                prop_assert_eq!(slice, buf.raw_line(idx));
            }
        }
        let _ = buf.display_line(query_row);
    }

    #[test]
    fn prop_flat_tree_tristate_invariants_hold_under_partial_selections(
        selected_flags in prop::collection::vec(any::<bool>(), 1..30)
    ) {
        let mut entries = Vec::with_capacity(selected_flags.len());
        for (i, &is_sel) in selected_flags.iter().enumerate() {
            let mut e = FileEntry::new(
                format!("crates/mod_a/file_{i:02}.rs"),
                256,
                FileKind::SourceCode,
            );
            e.set_selected(is_sel, false);
            entries.push(e);
        }

        let project = Project::new(
            PathBuf::from("/workspace"),
            entries,
            Preset::default(),
            Vec::new(),
        );
        let proj = FlatTreeProjection::build(&project, &HashSet::new(), "");

        let dir_node = proj
            .visible_nodes()
            .iter()
            .find(|n| n.path == "crates/mod_a" && n.is_dir())
            .unwrap();

        let all_true = selected_flags.iter().all(|&b| b);
        let all_false = selected_flags.iter().all(|&b| !b);

        if all_true {
            prop_assert_eq!(dir_node.check_state, TriState::Checked);
        } else if all_false {
            prop_assert_eq!(dir_node.check_state, TriState::Unchecked);
        } else {
            prop_assert_eq!(dir_node.check_state, TriState::Indeterminate);
        }
    }
}
