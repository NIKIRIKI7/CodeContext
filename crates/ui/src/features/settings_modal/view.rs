use core::preset::models::resolution::KeymapAction;
use core::system::ports::hotkey::HotkeyRegistrationStatus;
use core::system::ports::shell::ShellRegistrationStatus;
use core::system::ports::updater::{
    SelfInstallStatus, SemanticVersion, UpdateChannel, UpdateProgress, UpdateProgressPhase,
    UpdateStage,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use crate::features::settings_modal::state::{SettingsCategory, SettingsModalState};
use crate::locale::{AppLocale, UiLabels};
use crate::shared::containers::form_controls::{
    render_compact_toggle_pill, render_labeled_setting_row, render_segmented_tab,
};
use crate::shared::containers::modal_dialog::ModalDialogShell;
use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_icon};
use crate::theme::{
    FONT_FAMILY_MONO, FONT_FAMILY_UI, ThemeTokens, ThemeVariant, format_bytes_human,
    format_hotkey_for_current_os,
};

#[derive(Debug, Clone)]
pub struct SettingsModalView {
    pub(crate) state: Entity<SettingsModalState>,
    pub(crate) locale: AppLocale,
    pub(crate) theme_variant: ThemeVariant,
}

impl SettingsModalView {
    pub fn new(
        state: Entity<SettingsModalState>,
        locale: AppLocale,
        theme_variant: ThemeVariant,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_this, _model, cx| {
            cx.notify();
        })
        .detach();

        Self { state, locale, theme_variant }
    }

    pub fn sync_preferences(
        &mut self,
        locale: AppLocale,
        theme_variant: ThemeVariant,
        cx: &mut Context<Self>,
    ) {
        if self.locale != locale || self.theme_variant != theme_variant {
            self.locale = locale;
            self.theme_variant = theme_variant;
            cx.notify();
        }
    }

    fn render_appearance_section(&self, theme: &'static ThemeTokens) -> impl IntoElement + use<> {
        let labels = self.locale.labels();
        let colors = &theme.colors;
        let state_dark = self.state.clone();
        let state_light = self.state.clone();
        let state_ru = self.state.clone();
        let state_en = self.state.clone();

        let theme_switcher = render_segmented_pair(
            "settings-theme-dark",
            labels.btn_theme_dark,
            self.theme_variant == ThemeVariant::Dark,
            move |_ev, _win, cx| {
                state_dark.update(cx, |s, cx| {
                    s.set_theme_variant(ThemeVariant::Dark);
                    cx.notify();
                });
            },
            "settings-theme-light",
            labels.btn_theme_light,
            self.theme_variant == ThemeVariant::Light,
            move |_ev, _win, cx| {
                state_light.update(cx, |s, cx| {
                    s.set_theme_variant(ThemeVariant::Light);
                    cx.notify();
                });
            },
            theme,
        );

        let lang_switcher = render_segmented_pair(
            "settings-lang-ru",
            labels.lang_name_ru,
            self.locale == AppLocale::Ru,
            move |_ev, _win, cx| {
                state_ru.update(cx, |s, cx| {
                    s.set_locale(AppLocale::Ru);
                    cx.notify();
                });
            },
            "settings-lang-en",
            labels.lang_name_en,
            self.locale == AppLocale::En,
            move |_ev, _win, cx| {
                state_en.update(cx, |s, cx| {
                    s.set_locale(AppLocale::En);
                    cx.notify();
                });
            },
            theme,
        );

        div()
            .w_full()
            .p(px(theme.spacing.xl))
            .rounded(px(theme.radius.md))
            .bg(colors.bg_elevated)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(theme.spacing.sm))
            .child(
                div()
                    .font_family(FONT_FAMILY_UI)
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(labels.settings_section_appearance),
            )
            .child(render_labeled_setting_row(labels.settings_theme_label, theme_switcher, theme))
            .child(render_labeled_setting_row(labels.settings_language_label, lang_switcher, theme))
    }

    fn build_update_progress_panel(
        &self,
        update_progress: &UpdateProgress,
        update_error: Option<&str>,
        failed_reason: Option<&str>,
        theme: &'static ThemeTokens,
    ) -> AnyElement {
        let labels = self.locale.labels();
        let state_retry = self.state.clone();
        let state_panel_close = self.state.clone();
        let retry = (update_progress.phase == UpdateProgressPhase::Failed).then(|| {
            crate::features::main_window::updater::feedback::build_retry_button(
                "settings-update-retry-btn",
                labels,
                theme,
                move |_ev, _win, cx| {
                    spawn_update_or_self_install_action(state_retry.clone(), cx);
                },
            )
        });
        let close = matches!(
            update_progress.phase,
            UpdateProgressPhase::Succeeded | UpdateProgressPhase::Failed
        )
        .then(|| {
            crate::features::main_window::updater::feedback::build_close_button(
                "settings-update-close-btn",
                labels,
                theme,
                move |_ev, _win, cx| {
                    state_panel_close.update(cx, |s, cx| {
                        s.clear_update_error();
                        cx.notify();
                    });
                },
            )
        });
        crate::features::main_window::updater::feedback::render_update_progress_panel(
            labels,
            update_progress,
            update_error,
            failed_reason,
            theme,
            retry,
            close,
        )
    }

    fn render_system_section(
        &self,
        theme: &'static ThemeTokens,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = &theme.colors;
        let labels = self.locale.labels();
        let snap = self.state.read(cx);
        let shell_status = snap.shell_status().clone();
        let hotkey_status = snap.hotkey_status().clone();
        let is_recording = snap.is_recording_hotkey();
        let update_progress = snap.update_progress().clone();
        let update_error = snap.update_error().map(str::to_owned);
        let failed_reason = snap.last_stage_reason().map(str::to_owned);
        let show_update_panel = update_progress.phase != UpdateProgressPhase::Idle;

        let (shell_row_label, is_shell_active) = match shell_status {
            ShellRegistrationStatus::RegisteredHealthy => (labels.settings_context_menu_on, true),
            ShellRegistrationStatus::StaleExecutablePath { .. } => {
                (labels.settings_context_menu_stale, false)
            }
            ShellRegistrationStatus::NotRegistered => (labels.settings_context_menu_off, false),
        };

        let (hotkey_row_label, hotkey_badge, is_hk_active) = match hotkey_status {
            HotkeyRegistrationStatus::ConflictWithOtherApp { shortcut } => (
                labels.settings_hotkey_conflict_prefix,
                format_hotkey_for_current_os(&shortcut),
                false,
            ),
            HotkeyRegistrationStatus::UnsupportedByDisplayServer { hint_command } => {
                (labels.settings_hotkey_wayland_hint, hint_command.to_string(), false)
            }
            HotkeyRegistrationStatus::RegisteredActive { .. }
            | HotkeyRegistrationStatus::NotRegistered
            | HotkeyRegistrationStatus::InvalidShortcut { .. } => (
                labels.settings_hotkey_prefix,
                labels.btn_open_hotkeys_modal.to_owned(),
                is_recording,
            ),
        };

        let state_hk = self.state.clone();
        let state_shell = self.state.clone();
        let state_wiz = self.state.clone();

        let hk_button = UiButton::new("settings-cycle-hotkey", SharedString::from(hotkey_badge))
            .icon(UiIcon::Keyboard)
            .variant(if is_recording { ButtonVariant::Primary } else { ButtonVariant::FilterPill })
            .fixed_width(220.0)
            .with_theme(theme)
            .active(is_hk_active)
            .on_click(move |_ev, _win, cx| {
                state_hk.update(cx, |s, cx| {
                    s.open_hotkeys_modal();
                    cx.notify();
                });
            });

        let (channel_selector, update_button) = self.build_update_controls(theme, cx);
        let update_panel = show_update_panel.then(|| {
            self.build_update_progress_panel(
                &update_progress,
                update_error.as_deref(),
                failed_reason.as_deref(),
                theme,
            )
        });

        let shell_button = render_compact_toggle_pill(
            "settings-toggle-shell-menu",
            is_shell_active,
            self.locale,
            theme,
            move |_ev, _win, cx| {
                state_shell.update(cx, |s, cx| {
                    let _ = s.toggle_shell_context_menu();
                    cx.notify();
                });
            },
        );

        let mut section = div()
            .w_full()
            .p(px(theme.spacing.xl))
            .rounded(px(theme.radius.md))
            .bg(colors.bg_elevated)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(theme.spacing.xs))
            .child(
                div()
                    .font_family(FONT_FAMILY_UI)
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(labels.settings_section_system),
            )
            .child(render_labeled_setting_row(hotkey_row_label, hk_button, theme))
            .child(render_labeled_setting_row(shell_row_label, shell_button, theme))
            .child(render_labeled_setting_row(
                labels.settings_update_channel_label,
                channel_selector,
                theme,
            ))
            .child(render_labeled_setting_row(
                labels.settings_version_row_label,
                update_button,
                theme,
            ))
            .child(render_labeled_setting_row(
                labels.settings_installer_row_label,
                UiButton::new("settings-open-setup-wizard-btn", labels.settings_open_wizard_btn)
                    .icon(UiIcon::Package)
                    .variant(ButtonVariant::FilterPill)
                    .fixed_width(220.0)
                    .with_theme(theme)
                    .on_click(move |_ev, _win, cx| {
                        state_wiz.update(cx, |s, cx| {
                            s.open_setup_wizard();
                            cx.notify();
                        });
                    }),
                theme,
            ));
        if let Some(panel) = update_panel {
            section = section.child(panel);
        }
        section
    }

    fn build_update_controls(
        &self,
        theme: &'static ThemeTokens,
        cx: &Context<Self>,
    ) -> (gpui::Div, UiButton) {
        let colors = &theme.colors;
        let labels = self.locale.labels();
        let snap = self.state.read(cx);
        let active_channel = snap.update_channel();
        let update_button_label = format_update_action_label(
            labels,
            snap.current_version(),
            snap.self_install_status(),
            snap.update_stage(),
        );
        let is_update_cta = matches!(snap.update_stage(), UpdateStage::UpdateAvailable { .. });

        let state_ch_stable = self.state.clone();
        let state_ch_beta = self.state.clone();
        let state_ch_alpha = self.state.clone();
        let channel_selector = div()
            .w(px(220.0))
            .h(px(theme.layout.control_height))
            .p(px(2.0))
            .rounded(px(theme.radius.md))
            .bg(colors.bg_app)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(render_segment_item(
                "settings-ch-stable",
                labels.settings_channel_stable,
                active_channel == UpdateChannel::Stable,
                move |_ev, _win, cx| {
                    spawn_channel_switch_and_check(
                        state_ch_stable.clone(),
                        UpdateChannel::Stable,
                        cx,
                    );
                },
                theme,
            ))
            .child(render_segment_item(
                "settings-ch-beta",
                labels.settings_channel_beta,
                active_channel == UpdateChannel::Beta,
                move |_ev, _win, cx| {
                    spawn_channel_switch_and_check(state_ch_beta.clone(), UpdateChannel::Beta, cx);
                },
                theme,
            ))
            .child(render_segment_item(
                "settings-ch-alpha",
                labels.settings_channel_alpha,
                active_channel == UpdateChannel::Alpha,
                move |_ev, _win, cx| {
                    spawn_channel_switch_and_check(
                        state_ch_alpha.clone(),
                        UpdateChannel::Alpha,
                        cx,
                    );
                },
                theme,
            ));

        let is_update_busy = snap.is_update_busy();
        let state_upd = self.state.clone();
        let update_button =
            UiButton::new("settings-trigger-update", SharedString::from(update_button_label))
                .variant(if is_update_cta {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::FilterPill
                })
                .disabled(is_update_busy)
                .fixed_width(220.0)
                .with_theme(theme)
                .on_click(move |_ev, _win, cx| {
                    spawn_update_or_self_install_action(state_upd.clone(), cx);
                });

        (channel_selector, update_button)
    }

    fn render_safety_section(
        &self,
        theme: &'static ThemeTokens,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = &theme.colors;
        let labels = self.locale.labels();
        let cfg = self.state.read(cx).global_config();
        let auto_read_clipboard = cfg.auto_read_clipboard_on_apply;
        let create_backups = cfg.create_backups_by_default;
        let state_clip = self.state.clone();
        let state_bak = self.state.clone();

        let clip_btn = render_compact_toggle_pill(
            "settings-toggle-auto-clip",
            auto_read_clipboard,
            self.locale,
            theme,
            move |_ev, _win, cx| {
                state_clip.update(cx, |s, cx| {
                    let _ = s.toggle_auto_read_clipboard();
                    cx.notify();
                });
            },
        );

        let bak_btn = render_compact_toggle_pill(
            "settings-toggle-backups",
            create_backups,
            self.locale,
            theme,
            move |_ev, _win, cx| {
                state_bak.update(cx, |s, cx| {
                    let _ = s.toggle_create_backups_by_default();
                    cx.notify();
                });
            },
        );

        div()
            .w_full()
            .p(px(theme.spacing.xl))
            .rounded(px(theme.radius.md))
            .bg(colors.bg_elevated)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(theme.spacing.xs))
            .child(
                div()
                    .font_family(FONT_FAMILY_UI)
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(labels.settings_section_safety),
            )
            .child(render_labeled_setting_row(labels.settings_auto_clipboard, clip_btn, theme))
            .child(render_labeled_setting_row(labels.settings_create_backups, bak_btn, theme))
    }

    fn render_keymap_section(
        &self,
        theme: &'static ThemeTokens,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = &theme.colors;
        let labels = self.locale.labels();
        let snap = self.state.read(cx);
        let cfg = snap.global_config();
        let recording_action = snap.recording_action();

        let mut list_col = div().w_full().flex().flex_col().gap(px(theme.spacing.xs));
        for (idx, action) in KeymapAction::ALL.into_iter().enumerate() {
            let is_rec = recording_action == Some(action);
            let raw_shortcut = cfg.keymap.shortcut_for(action, &cfg.global_hotkey);
            let badge_text = if is_rec {
                self.locale.hotkey_recording_label().to_owned()
            } else {
                format_hotkey_for_current_os(raw_shortcut)
            };
            let state_row = self.state.clone();
            let btn = UiButton::new(("hotkey-action-btn", idx), SharedString::from(badge_text))
                .icon(UiIcon::Keyboard)
                .variant(if is_rec { ButtonVariant::Primary } else { ButtonVariant::FilterPill })
                .fixed_width(184.0)
                .with_theme(theme)
                .active(is_rec)
                .on_click(move |_ev, _win, cx| {
                    state_row.update(cx, |s, cx| {
                        s.toggle_recording_action(action);
                        cx.notify();
                    });
                });
            list_col = list_col.child(render_labeled_setting_row(
                action_label_for(action, labels),
                btn,
                theme,
            ));
        }

        let state_reset = self.state.clone();
        let header_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_family(FONT_FAMILY_UI)
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(labels.hotkeys_modal_title),
            )
            .child(
                UiButton::new("hotkeys-reset-defaults-btn", labels.btn_reset_hotkeys)
                    .icon(UiIcon::RotateCcw)
                    .variant(ButtonVariant::Ghost)
                    .with_theme(theme)
                    .on_click(move |_ev, _win, cx| {
                        state_reset.update(cx, |s, cx| {
                            s.reset_all_shortcuts_to_default();
                            cx.notify();
                        });
                    }),
            );

        div()
            .w_full()
            .p(px(theme.spacing.xl))
            .rounded(px(theme.radius.md))
            .bg(colors.bg_elevated)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(theme.spacing.sm))
            .child(header_row)
            .child(list_col)
    }

    fn render_maintenance_section(
        &self,
        theme: &'static ThemeTokens,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = &theme.colors;
        let labels = self.locale.labels();
        let snap = self.state.read(cx);
        let project_root = std::env::current_dir().ok();
        let stats = snap.container().inspect_housekeeping(project_root.as_deref());

        let state_bak = self.state.clone();
        let state_tmp = self.state.clone();
        let state_all = self.state.clone();

        let backups_info =
            format!("{} · {}", stats.backups_count, format_bytes_human(stats.backups_bytes));
        let temp_info =
            format!("{} · {}", stats.temp_files_count, format_bytes_human(stats.temp_files_bytes));

        let clean_backups_btn =
            UiButton::new("settings-clean-backups-btn", SharedString::from(backups_info))
                .icon(UiIcon::RotateCcw)
                .variant(ButtonVariant::Secondary)
                .with_theme(theme)
                .on_click(move |_ev, _win, cx| {
                    let root = std::env::current_dir().ok();
                    state_bak.update(cx, |s, cx| {
                        let _ =
                            s.container().clean_housekeeping(root.as_deref(), true, false, false);
                        cx.notify();
                    });
                });

        let clean_tmp_btn = UiButton::new("settings-clean-tmp-btn", SharedString::from(temp_info))
            .icon(UiIcon::RotateCcw)
            .variant(ButtonVariant::Secondary)
            .with_theme(theme)
            .on_click(move |_ev, _win, cx| {
                let root = std::env::current_dir().ok();
                state_tmp.update(cx, |s, cx| {
                    let _ = s.container().clean_housekeeping(root.as_deref(), false, true, false);
                    cx.notify();
                });
            });

        let clean_all_btn = UiButton::new("settings-clean-all-btn", labels.settings_clean_all_btn)
            .icon(UiIcon::Check)
            .variant(ButtonVariant::Danger)
            .with_theme(theme)
            .on_click(move |_ev, _win, cx| {
                let root = std::env::current_dir().ok();
                state_all.update(cx, |s, cx| {
                    let _ = s.container().clean_housekeeping(root.as_deref(), true, true, false);
                    cx.notify();
                });
            });

        div()
            .w_full()
            .p(px(theme.spacing.xl))
            .rounded(px(theme.radius.md))
            .bg(colors.bg_elevated)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(theme.spacing.sm))
            .child(
                div()
                    .font_family(FONT_FAMILY_UI)
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(labels.settings_housekeeping_title),
            )
            .child(render_labeled_setting_row(
                labels.settings_housekeeping_backups,
                clean_backups_btn,
                theme,
            ))
            .child(render_labeled_setting_row(
                labels.settings_housekeeping_temp,
                clean_tmp_btn,
                theme,
            ))
            .child(
                div()
                    .w_full()
                    .pt(px(theme.spacing.xs))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(FONT_FAMILY_MONO)
                            .text_xs()
                            .text_color(colors.text_muted)
                            .child("CLI: codecontext --clean [all|backups|tmp]"),
                    )
                    .child(clean_all_btn),
            )
    }

    fn render_category_sidebar(
        &self,
        active_cat: SettingsCategory,
        theme: &'static ThemeTokens,
    ) -> impl IntoElement + use<> {
        let colors = &theme.colors;
        let labels = self.locale.labels();
        let is_en = self.locale == AppLocale::En;

        let _ = is_en;
        let items: &[(&str, UiIcon, &str, SettingsCategory)] = &[
            (
                "settings-cat-appearance",
                UiIcon::SlidersHorizontal,
                labels.settings_cat_appearance,
                SettingsCategory::Appearance,
            ),
            (
                "settings-cat-panels",
                UiIcon::Puzzle,
                labels.settings_cat_panels,
                SettingsCategory::PanelsAndBar,
            ),
            (
                "settings-cat-keymap",
                UiIcon::Keyboard,
                labels.settings_cat_keymap,
                SettingsCategory::Keymap,
            ),
            (
                "settings-cat-safety",
                UiIcon::Lock,
                labels.settings_cat_safety,
                SettingsCategory::Safety,
            ),
            (
                "settings-cat-system",
                UiIcon::Package,
                labels.settings_cat_system,
                SettingsCategory::SystemAndUpdates,
            ),
        ];

        let mut col = div()
            .w(px(196.0))
            .flex_shrink_0()
            .pr(px(theme.spacing.md))
            .border_r_1()
            .border_color(colors.border)
            .flex()
            .flex_col()
            .gap(px(theme.spacing.xs));

        for &(id, icon, title, cat) in items {
            let is_active = active_cat == cat;
            let hover_bg = colors.bg_hover;
            let state_cat = self.state.clone();
            let item = div()
                .id(id)
                .w_full()
                .h(px(32.0))
                .px(px(theme.spacing.md))
                .rounded(px(theme.radius.md))
                .border_1()
                .border_color(if is_active { colors.border_active } else { colors.bg_panel })
                .bg(if is_active { colors.bg_elevated } else { colors.bg_panel })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.spacing.sm))
                .on_click(move |_ev, _win, cx| {
                    state_cat.update(cx, |s, cx| {
                        s.set_active_category(cat);
                        cx.notify();
                    });
                })
                .child(render_icon(
                    icon,
                    14.0,
                    if is_active { colors.cyan } else { colors.text_secondary },
                ))
                .child(
                    div()
                        .font_family(FONT_FAMILY_UI)
                        .text_xs()
                        .text_color(if is_active {
                            colors.text_primary
                        } else {
                            colors.text_secondary
                        })
                        .child(title),
                );
            col = col.child(item);
        }

        col
    }
}

#[allow(clippy::too_many_arguments)]
fn render_segmented_pair(
    left_id: &'static str,
    left_label: &'static str,
    left_active: bool,
    on_left: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    right_id: &'static str,
    right_label: &'static str,
    right_active: bool,
    on_right: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    theme: &'static ThemeTokens,
) -> impl IntoElement {
    let colors = &theme.colors;
    div()
        .w(px(220.0))
        .h(px(theme.layout.control_height))
        .p(px(2.0))
        .rounded(px(theme.radius.md))
        .bg(colors.bg_app)
        .border_1()
        .border_color(colors.border)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .child(render_segment_item(left_id, left_label, left_active, on_left, theme))
        .child(render_segment_item(right_id, right_label, right_active, on_right, theme))
}

fn render_segment_item(
    id: &'static str,
    label: &'static str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    theme: &'static ThemeTokens,
) -> impl IntoElement {
    render_segmented_tab(id, label, active, true, true, theme, on_click)
}

fn spawn_update_or_self_install_action(state_upd: Entity<SettingsModalState>, cx: &mut App) {
    if state_upd.read(cx).is_update_busy() {
        return;
    }
    let (container, channel, repo_url, is_portable, has_available, is_ready_to_restart) = {
        let snap = state_upd.read(cx);
        (
            snap.container().clone(),
            snap.update_channel(),
            snap.global_config().update_repo_url.clone(),
            !snap.self_install_status().is_installed(),
            matches!(snap.update_stage(), UpdateStage::UpdateAvailable { .. }),
            matches!(snap.update_stage(), UpdateStage::ReadyToRestart { .. }),
        )
    };
    if is_ready_to_restart {
        if container.updater().restart_into_updated_binary().is_ok() {
            cx.quit();
        }
        return;
    }
    crate::features::main_window::updater::feedback::spawn_update_operation(
        state_upd,
        cx,
        move || {
            use core::system::ports::shell::{ShellIntegrationPort as _, ShellMenuConfig};
            use core::system::ports::updater::UpdaterPort as _;
            if is_portable {
                if let Ok(SelfInstallStatus::InstalledCanonical { install_path }) =
                    container.updater().perform_self_install()
                {
                    let cfg = ShellMenuConfig::with_executable(install_path);
                    let _ = container.shell_integration().register_with_config(&cfg);
                }
                Ok(container.updater().stage())
            } else if has_available {
                container.updater().apply_staged_update()
            } else {
                container.updater().check_for_updates(channel, &repo_url)
            }
        },
    );
}

fn spawn_channel_switch_and_check(
    state: Entity<SettingsModalState>,
    channel: UpdateChannel,
    cx: &mut App,
) {
    if state.read(cx).is_update_busy() {
        return;
    }
    let (container, repo_url) = state.update(cx, |s, cx| {
        let _ = s.select_update_channel(channel);
        cx.notify();
        (s.container().clone(), s.global_config().update_repo_url.clone())
    });

    crate::features::main_window::updater::feedback::spawn_update_operation(state, cx, move || {
        use core::system::ports::updater::UpdaterPort as _;
        container.updater().check_for_updates(channel, &repo_url)
    });
}

fn format_update_action_label(
    labels: &'static UiLabels,
    current_version: SemanticVersion,
    install_status: &SelfInstallStatus,
    stage: &UpdateStage,
) -> String {
    if matches!(install_status, SelfInstallStatus::PortableMode { .. }) {
        return format!("v{current_version} · {}", labels.updater_btn_self_install);
    }
    match stage {
        UpdateStage::Idle => format!("v{current_version} · {}", labels.updater_btn_check),
        UpdateStage::UpToDate { version } => {
            format!("v{version} · {}", labels.updater_status_up_to_date)
        }
        UpdateStage::UpdateAvailable { version, .. } => {
            format!(
                "{} v{version} · {}",
                labels.updater_btn_apply_prefix, labels.updater_btn_apply_action
            )
        }
        UpdateStage::ReadyToRestart { version } => {
            format!("v{version} · {}", labels.updater_status_ready_restart)
        }
        UpdateStage::Failed { .. } => {
            format!("v{current_version} · {}", labels.updater_status_failed)
        }
    }
}

const fn action_label_for(action: KeymapAction, labels: &'static UiLabels) -> &'static str {
    match action {
        KeymapAction::GlobalHotkey => labels.hotkey_action_global,
        KeymapAction::OpenProject => labels.hotkey_action_open_project,
        KeymapAction::SearchFiles => labels.hotkey_action_search_files,
        KeymapAction::RescanProject => labels.hotkey_action_rescan,
        KeymapAction::CopyContext => labels.hotkey_action_copy_context,
        KeymapAction::PasteResponse => labels.hotkey_action_paste_response,
        KeymapAction::ApplyChanges => labels.hotkey_action_apply_changes,
        KeymapAction::UndoChanges => labels.hotkey_action_undo_changes,
        KeymapAction::ToggleTerminal => labels.hotkey_action_toggle_terminal,
    }
}

impl Render for SettingsModalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme_variant.tokens();
        let labels = self.locale.labels();
        let active_cat = self.state.read(cx).active_category();
        let is_json_mode = self.state.read(cx).is_json_editor_mode();
        let is_wizard_open = self.state.read(cx).wizard().is_open;
        let state_close = self.state.clone();
        let state_json_toggle = self.state.clone();

        let json_toggle_btn = UiButton::new(
            "settings-toggle-json-mode-btn",
            if is_json_mode { "GUI" } else { "{ } settings.json" },
        )
        .icon(UiIcon::FileCode)
        .variant(if is_json_mode { ButtonVariant::Primary } else { ButtonVariant::FilterPill })
        .with_theme(theme)
        .on_click(move |_ev, _win, cx| {
            state_json_toggle.update(cx, |s, cx| {
                s.toggle_json_editor_mode();
                cx.notify();
            });
        });

        let body_content = if is_wizard_open {
            self.render_setup_wizard_body(theme, cx).into_any_element()
        } else if is_json_mode {
            self.render_live_json_editor(theme, cx).into_any_element()
        } else {
            let sidebar = self.render_category_sidebar(active_cat, theme);
            let active_section = match active_cat {
                SettingsCategory::Appearance => {
                    self.render_appearance_section(theme).into_any_element()
                }
                SettingsCategory::PanelsAndBar => {
                    self.render_modules_and_panels_section(theme, cx).into_any_element()
                }
                SettingsCategory::Keymap => {
                    self.render_keymap_section(theme, cx).into_any_element()
                }
                SettingsCategory::Safety | SettingsCategory::Maintenance => div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(theme.spacing.md))
                    .child(self.render_safety_section(theme, cx))
                    .child(self.render_maintenance_section(theme, cx))
                    .into_any_element(),
                SettingsCategory::SystemAndUpdates => {
                    self.render_system_section(theme, cx).into_any_element()
                }
            };

            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex()
                .flex_row()
                .gap(px(theme.spacing.lg))
                .overflow_hidden()
                .child(sidebar)
                .child(
                    div()
                        .id("settings-category-content-scroll")
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .overflow_y_scroll()
                        .child(active_section),
                )
                .into_any_element()
        };

        ModalDialogShell::new(
            "settings-modal-backdrop",
            "settings-modal-dialog",
            "settings-close-modal-btn",
            labels.settings_modal_title,
        )
        .width(720.0)
        .fixed_height(490.0)
        .leading_icon(UiIcon::Settings)
        .header_badge(json_toggle_btn)
        .with_header_border(true)
        .with_theme(theme)
        .on_close(move |_ev, _win, cx| {
            state_close.update(cx, |s, cx| {
                s.request_close();
                cx.notify();
            });
        })
        .child(body_content)
    }
}
