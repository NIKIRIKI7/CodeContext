use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core::system::ports::updater::{
    UpdateProgress, UpdateProgressPhase, UpdateStage, UpdaterPortError,
};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, Entity, IntoElement,
    ParentElement as _, SharedString, Styled as _, Window, div, ease_in_out, px, relative,
};

use crate::features::settings_modal::state::SettingsModalState;
use crate::locale::UiLabels;
use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_icon};
use crate::theme::{FONT_FAMILY_MONO, FONT_FAMILY_UI, ThemeTokens, format_bytes_human};

/// Background worker result used by both the settings modal and the update modal.
pub(crate) type UpdateWorkerResult = Result<UpdateStage, UpdaterPortError>;

/// Starts an updater operation and drives a lightweight foreground poller so the
/// progress panel updates while the blocking network/install work runs off-thread.
pub(crate) fn spawn_update_operation(
    state: Entity<SettingsModalState>,
    cx: &mut App,
    operation: impl FnOnce() -> UpdateWorkerResult + Send + 'static,
) {
    spawn_update_operation_internal(state, cx, operation, false);
}

/// Starts an updater operation that also restarts into the updated binary.
pub(crate) fn spawn_update_and_restart(
    state: Entity<SettingsModalState>,
    cx: &mut App,
    operation: impl FnOnce() -> UpdateWorkerResult + Send + 'static,
) {
    spawn_update_operation_internal(state, cx, operation, true);
}

fn spawn_update_operation_internal(
    state: Entity<SettingsModalState>,
    cx: &mut App,
    operation: impl FnOnce() -> UpdateWorkerResult + Send + 'static,
    restart_after_success: bool,
) {
    cx.spawn(async move |cx| {
        let _ = state.update(cx, |s, cx| {
            s.begin_update_operation();
            cx.notify();
        });

        let done = Arc::new(AtomicBool::new(false));
        let slot: Arc<Mutex<Option<UpdateWorkerResult>>> = Arc::new(Mutex::new(None));
        let done_bg = Arc::clone(&done);
        let slot_bg = Arc::clone(&slot);
        cx.background_executor()
            .spawn(async move {
                let result = operation();
                if let Ok(mut guard) = slot_bg.lock() {
                    *guard = Some(result);
                }
                done_bg.store(true, Ordering::Release);
            })
            .detach();

        while !done.load(Ordering::Acquire) {
            cx.background_executor().timer(Duration::from_millis(60)).await;
            let _ = state.update(cx, |s, cx| {
                if s.poll_update_progress() {
                    cx.notify();
                }
            });
        }

        let result = slot.lock().ok().and_then(|mut guard| guard.take());
        let mut should_restart = false;
        let mut container_for_restart = None;
        let _ = state.update(cx, |s, cx| {
            s.sync_from_container();
            match result {
                Some(Ok(outcome)) => {
                    if let UpdateStage::Failed { reason } = &outcome {
                        s.record_update_error(reason.clone());
                    } else {
                        s.clear_update_error();
                    }
                    should_restart = restart_after_success
                        && matches!(outcome, UpdateStage::ReadyToRestart { .. });
                }
                Some(Err(err)) => s.record_update_error(err.to_string()),
                None => {
                    s.record_update_error(String::from("updater worker did not return a result"));
                }
            }
            if should_restart {
                container_for_restart = Some(s.container().clone());
            }
            cx.notify();
        });
        if let Some(container) = container_for_restart {
            let restart = container.updater().restart_into_updated_binary().is_ok();
            let _ = state.update(cx, |s, cx| {
                s.poll_update_progress();
                cx.notify();
            });
            if restart {
                let _ = cx.update(|app| app.quit());
            }
        }
    })
    .detach();
}

/// Returns the localized status label for a progress phase.
pub(crate) fn progress_phase_label(
    labels: &'static UiLabels,
    progress: &UpdateProgress,
) -> &'static str {
    match progress.phase {
        UpdateProgressPhase::Idle | UpdateProgressPhase::Checking => {
            labels.updater_progress_checking
        }
        UpdateProgressPhase::Downloading => labels.updater_progress_downloading,
        UpdateProgressPhase::Verifying => labels.updater_progress_verifying,
        UpdateProgressPhase::Installing => labels.updater_progress_installing,
        UpdateProgressPhase::Restarting => labels.updater_progress_restarting,
        UpdateProgressPhase::Succeeded => labels.updater_progress_success,
        UpdateProgressPhase::Failed => labels.updater_progress_error,
    }
}

/// Formats the compact progress counter shown next to the phase label.
pub(crate) fn format_progress_counter(
    labels: &'static UiLabels,
    progress: &UpdateProgress,
) -> String {
    if let Some(percent) = progress.percent() {
        return format!("{percent}%");
    }
    if progress.bytes_downloaded > 0 {
        return format!(
            "{} {}",
            format_bytes_human(progress.bytes_downloaded),
            labels.updater_progress_bytes
        );
    }
    String::new()
}

/// Renders the shared animated updater progress/result panel.
pub(crate) fn render_update_progress_panel(
    labels: &'static UiLabels,
    progress: &UpdateProgress,
    error: Option<&str>,
    error_reason: Option<&str>,
    theme: &'static ThemeTokens,
    retry: Option<AnyElement>,
    close: Option<AnyElement>,
) -> AnyElement {
    let colors = &theme.colors;
    let (tone, show_icon) = match progress.phase {
        UpdateProgressPhase::Succeeded => (colors.success, Some(UiIcon::Check)),
        UpdateProgressPhase::Failed => (colors.danger, Some(UiIcon::Info)),
        UpdateProgressPhase::Idle
        | UpdateProgressPhase::Checking
        | UpdateProgressPhase::Downloading
        | UpdateProgressPhase::Verifying
        | UpdateProgressPhase::Installing
        | UpdateProgressPhase::Restarting => (colors.cyan, None),
    };

    let phase_label = progress_phase_label(labels, progress);
    let counter = format_progress_counter(labels, progress);

    let mut title_row = div().flex().flex_row().items_center().gap(px(theme.spacing.sm));
    if let Some(icon) = show_icon {
        title_row = title_row.child(render_icon(icon, 14.0, tone));
    } else if progress.is_active() {
        title_row = title_row.child(render_activity_dot(theme));
    }
    title_row = title_row
        .child(div().font_family(FONT_FAMILY_UI).text_xs().text_color(tone).child(phase_label));

    let mut header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.sm))
        .child(title_row);
    if !counter.is_empty() {
        header = header.child(
            div()
                .font_family(FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(SharedString::from(counter)),
        );
    }

    let border_color = match progress.phase {
        UpdateProgressPhase::Failed => colors.danger,
        UpdateProgressPhase::Succeeded => colors.success,
        _ => colors.border,
    };

    let mut panel = div()
        .w_full()
        .p(px(theme.spacing.lg))
        .rounded(px(theme.radius.md))
        .bg(colors.bg_elevated)
        .border_1()
        .border_color(border_color)
        .flex()
        .flex_col()
        .gap(px(theme.spacing.sm))
        .child(header);

    if progress.phase != UpdateProgressPhase::Failed {
        panel = panel.child(render_progress_bar(progress, theme));
    }

    let reason_text = error
        .filter(|s| !s.trim().is_empty())
        .or_else(|| error_reason.filter(|s| !s.trim().is_empty()));
    if let Some(reason) = reason_text {
        panel = panel.child(
            div()
                .w_full()
                .font_family(FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.danger)
                .child(SharedString::from(reason.to_owned())),
        );
    }

    if progress.phase == UpdateProgressPhase::Succeeded {
        panel = panel.child(
            div()
                .font_family(FONT_FAMILY_UI)
                .text_xs()
                .text_color(colors.text_secondary)
                .child(labels.updater_progress_success),
        );
    }

    if retry.is_some() || close.is_some() {
        let mut actions = div().w_full().flex().flex_row().justify_end().gap(px(theme.spacing.sm));
        if let Some(retry_el) = retry {
            actions = actions.child(retry_el);
        }
        if let Some(close_el) = close {
            actions = actions.child(close_el);
        }
        panel = panel.child(actions);
    }

    panel.into_any_element()
}

fn render_activity_dot(theme: &'static ThemeTokens) -> AnyElement {
    render_icon(UiIcon::RotateCcw, 13.0, theme.colors.cyan)
        .with_animation(
            "updater-activity-dot",
            Animation::new(Duration::from_millis(900)).repeat().with_easing(ease_in_out),
            |this, delta| this.opacity(0.35 + 0.65 * delta),
        )
        .into_any_element()
}

fn render_progress_bar(progress: &UpdateProgress, theme: &'static ThemeTokens) -> AnyElement {
    let colors = &theme.colors;
    let fill_fraction = match progress.percent() {
        Some(percent) => (f32::from(percent) / 100.0).clamp(0.0, 1.0),
        None if progress.phase == UpdateProgressPhase::Downloading => 0.18,
        None => 0.35,
    };
    let is_indeterminate =
        progress.bytes_total.is_none() && progress.bytes_downloaded == 0 && progress.is_active();
    let fill_color = match progress.phase {
        UpdateProgressPhase::Succeeded => colors.success,
        UpdateProgressPhase::Failed => colors.danger,
        _ => colors.cyan,
    };

    let bar = div()
        .w_full()
        .h(px(6.0))
        .rounded(px(99.0))
        .bg(colors.bg_app)
        .overflow_hidden()
        .child(div().h_full().w(relative(fill_fraction)).rounded(px(99.0)).bg(fill_color));

    if is_indeterminate {
        bar.with_animation(
            "updater-progress-indeterminate",
            Animation::new(Duration::from_millis(1100)).repeat().with_easing(ease_in_out),
            |this, delta| this.opacity(0.55 + 0.45 * delta),
        )
        .into_any_element()
    } else {
        bar.into_any_element()
    }
}

#[inline]
pub(crate) fn build_retry_button(
    id: &'static str,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    UiButton::new(id, labels.updater_progress_retry)
        .variant(ButtonVariant::Secondary)
        .with_theme(theme)
        .on_click(on_click)
        .into_any_element()
}

#[inline]
pub(crate) fn build_close_button(
    id: &'static str,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    UiButton::new(id, labels.updater_progress_close)
        .variant(ButtonVariant::Primary)
        .with_theme(theme)
        .on_click(on_click)
        .into_any_element()
}
