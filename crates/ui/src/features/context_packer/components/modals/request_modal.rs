use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use core::packing::values::context_request::{
    ContextRequestResolution, RequestMatchKind, RequestSelectionStrategy,
};
use gpui::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::locale::UiLabels;
use crate::shared::primitives::badge::{Badge, BadgeVariant};
use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_icon};
use crate::theme::{FONT_FAMILY_MONO, FONT_FAMILY_UI, ThemeTokens};

pub type RequestModalActionCallback = Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
pub type RequestStrategyCallback =
    Arc<dyn Fn(RequestSelectionStrategy, &mut Window, &mut App) + 'static>;
pub type AmbiguousChoiceCallback = Arc<dyn Fn(&str, &str, &mut Window, &mut App) + 'static>;

#[derive(Debug, Clone)]
pub struct ContextRequestModalProps {
    pub raw_input: String,
    pub resolution: ContextRequestResolution,
    pub strategy: RequestSelectionStrategy,
    pub ambiguous_choices: BTreeMap<String, String>,
    pub effective_target_count: usize,
    pub labels: &'static UiLabels,
    pub theme: &'static ThemeTokens,
}

#[derive(Clone, Default)]
struct RequestModalCallbacks {
    paste_clipboard: Option<RequestModalActionCallback>,
    clear_input: Option<RequestModalActionCallback>,
    select_strategy: Option<RequestStrategyCallback>,
    toggle_ambiguous_choice: Option<AmbiguousChoiceCallback>,
    apply_only: Option<RequestModalActionCallback>,
    apply_and_copy: Option<RequestModalActionCallback>,
    close: Option<RequestModalActionCallback>,
}

#[derive(IntoElement)]
pub struct ContextRequestModalComponent {
    props: ContextRequestModalProps,
    callbacks: RequestModalCallbacks,
}

impl fmt::Debug for ContextRequestModalComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContextRequestModalComponent")
            .field("effective_target_count", &self.props.effective_target_count)
            .finish_non_exhaustive()
    }
}

impl ContextRequestModalComponent {
    #[inline]
    pub fn new(props: ContextRequestModalProps) -> Self {
        Self { props, callbacks: RequestModalCallbacks::default() }
    }

    #[must_use]
    #[inline]
    pub fn on_paste_clipboard(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.paste_clipboard = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_clear_input(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.clear_input = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_select_strategy(
        mut self,
        handler: impl Fn(RequestSelectionStrategy, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.select_strategy = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_ambiguous_choice(
        mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_ambiguous_choice = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_apply_only(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.apply_only = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_apply_and_copy(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.apply_and_copy = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.close = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for ContextRequestModalComponent {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.props.theme;
        let colors = &theme.colors;
        let labels = self.props.labels;

        let header = render_header(labels, theme, self.callbacks.close.as_ref());
        let toolbar = render_toolbar(&self.props, &self.callbacks);
        let summary = render_summary_badges(&self.props);
        let body = render_results_body(&self.props, &self.callbacks);
        let footer = render_footer(&self.props, &self.callbacks);

        let backdrop_color = Rgba { r: 0.02, g: 0.03, b: 0.05, a: 0.72 };
        let mut backdrop = div()
            .id("context-request-modal-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(backdrop_color)
            .flex()
            .items_center()
            .justify_center()
            .p(px(theme.spacing.xxl));

        if let Some(close_fn) = self.callbacks.close {
            backdrop = backdrop.on_click(move |ev, w, c| close_fn(ev, w, c));
        }

        backdrop.child(
            div()
                .id("context-request-modal-dialog")
                .on_click(|_ev, _win, cx| {
                    cx.stop_propagation();
                })
                .w(px(660.0))
                .p(px(theme.spacing.xxl))
                .rounded(px(theme.radius.lg))
                .bg(colors.bg_panel)
                .border_1()
                .border_color(colors.border_active)
                .flex()
                .flex_col()
                .gap(px(theme.spacing.md))
                .child(header)
                .child(
                    div()
                        .font_family(FONT_FAMILY_UI)
                        .text_xs()
                        .text_color(colors.text_secondary)
                        .child(labels.request_modal_subtitle),
                )
                .child(toolbar)
                .child(summary)
                .child(body)
                .child(footer),
        )
    }
}

fn render_header(
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    on_close: Option<&RequestModalActionCallback>,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let mut close_btn = UiButton::icon_only("request-modal-close-btn", UiIcon::X)
        .variant(ButtonVariant::Ghost)
        .with_theme(theme);
    if let Some(cb) = on_close {
        let cb_clone = Arc::clone(cb);
        close_btn = close_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
    }

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.spacing.sm))
                .child(render_icon(UiIcon::Search, 15.0, colors.cyan))
                .child(
                    div()
                        .font_family(FONT_FAMILY_UI)
                        .text_sm()
                        .text_color(colors.text_primary)
                        .child(labels.request_modal_title),
                ),
        )
        .child(close_btn)
}

fn render_toolbar(
    props: &ContextRequestModalProps,
    callbacks: &RequestModalCallbacks,
) -> impl IntoElement + use<> {
    let theme = props.theme;
    let colors = &theme.colors;
    let labels = props.labels;

    let mut paste_btn = UiButton::new("request-modal-paste-btn", labels.btn_paste_clipboard)
        .icon(UiIcon::ClipboardPaste)
        .variant(ButtonVariant::Primary)
        .with_theme(theme);
    if let Some(ref cb) = callbacks.paste_clipboard {
        let cb_clone = Arc::clone(cb);
        paste_btn = paste_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
    }

    let mut left_group =
        div().flex().flex_row().items_center().gap(px(theme.spacing.xs)).child(paste_btn);

    if !props.raw_input.is_empty() {
        let mut clear_btn = UiButton::new("request-modal-clear-btn", labels.request_btn_clear)
            .icon(UiIcon::RotateCcw)
            .variant(ButtonVariant::Ghost)
            .with_theme(theme);
        if let Some(ref cb) = callbacks.clear_input {
            let cb_clone = Arc::clone(cb);
            clear_btn = clear_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
        }
        left_group = left_group.child(clear_btn);
    }

    let strategy_tabs: &[(&str, &str, RequestSelectionStrategy)] = &[
        (
            "req-strategy-replace",
            labels.request_strategy_replace,
            RequestSelectionStrategy::ReplaceSelection,
        ),
        ("req-strategy-add", labels.request_strategy_add, RequestSelectionStrategy::AddToSelection),
    ];

    let mut strategy_bar = div()
        .h(px(28.0))
        .p(px(2.0))
        .rounded(px(theme.radius.md))
        .bg(colors.bg_app)
        .border_1()
        .border_color(colors.border)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0));

    for &(id, text, strat) in strategy_tabs {
        let is_active = props.strategy == strat;
        let hover_bg = colors.bg_hover;
        let mut tab = div()
            .id(id)
            .px(px(theme.spacing.md))
            .h_full()
            .rounded(px(theme.radius.sm))
            .bg(if is_active { colors.bg_elevated } else { colors.bg_app })
            .border_1()
            .border_color(if is_active { colors.border_active } else { colors.bg_app })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_FAMILY_UI)
            .text_xs()
            .text_color(if is_active { colors.text_primary } else { colors.text_secondary })
            .child(text);

        if let Some(ref cb) = callbacks.select_strategy {
            let cb_clone = Arc::clone(cb);
            tab = tab.on_click(move |_ev, w, c| cb_clone(strat, w, c));
        }
        strategy_bar = strategy_bar.child(tab);
    }

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.sm))
        .child(left_group)
        .child(strategy_bar)
}

fn render_summary_badges(props: &ContextRequestModalProps) -> impl IntoElement + use<> {
    let theme = props.theme;
    let labels = props.labels;
    let res = &props.resolution;

    let mut row =
        div().w_full().flex().flex_row().flex_wrap().items_center().gap(px(theme.spacing.xs));

    row = row.child(
        Badge::new(
            format!("{}: {}", labels.request_stat_matched, props.effective_target_count),
            if props.effective_target_count > 0 {
                BadgeVariant::Success
            } else {
                BadgeVariant::Neutral
            },
        )
        .with_theme(theme),
    );

    if !res.ambiguous.is_empty() {
        row = row.child(
            Badge::new(
                format!("{}: {}", labels.request_stat_ambiguous, res.ambiguous.len()),
                BadgeVariant::Warning,
            )
            .with_theme(theme),
        );
    }
    if !res.not_found.is_empty() {
        row = row.child(
            Badge::new(
                format!("{}: {}", labels.request_stat_not_found, res.not_found.len()),
                BadgeVariant::Neutral,
            )
            .with_theme(theme),
        );
    }
    if !res.blocked_secrets.is_empty() {
        row = row.child(
            Badge::new(
                format!("{}: {}", labels.request_stat_secrets, res.blocked_secrets.len()),
                BadgeVariant::Danger,
            )
            .with_theme(theme),
        );
    }
    if !res.blocked_sandbox.is_empty() {
        row = row.child(
            Badge::new(
                format!("{}: {}", labels.request_stat_sandbox, res.blocked_sandbox.len()),
                BadgeVariant::Danger,
            )
            .with_theme(theme),
        );
    }

    row
}

fn render_results_body(
    props: &ContextRequestModalProps,
    callbacks: &RequestModalCallbacks,
) -> impl IntoElement + use<> {
    let theme = props.theme;
    let colors = &theme.colors;
    let labels = props.labels;
    let res = &props.resolution;

    let mut container = div()
        .id("context-request-results-scroll")
        .w_full()
        .h(px(290.0))
        .overflow_y_scroll()
        .p(px(theme.spacing.lg))
        .rounded(px(theme.radius.md))
        .bg(colors.bg_app)
        .border_1()
        .border_color(colors.border)
        .flex()
        .flex_col()
        .gap(px(theme.spacing.md));

    if props.raw_input.trim().is_empty() || res.is_empty() {
        return container.child(
            div()
                .font_family(FONT_FAMILY_UI)
                .text_xs()
                .text_color(colors.text_muted)
                .child(labels.request_empty_hint),
        );
    }

    if !res.matched.is_empty() {
        container = container.child(render_matched_section(res, labels, theme));
    }
    if !res.ambiguous.is_empty() {
        container = container.child(render_ambiguous_section(props, callbacks));
    }
    if !res.blocked_secrets.is_empty() || !res.blocked_sandbox.is_empty() {
        container = container.child(render_blocked_section(res, labels, theme));
    }
    if !res.not_found.is_empty() {
        container = container.child(render_not_found_section(res, labels, theme));
    }

    container
}

fn render_matched_section(
    res: &ContextRequestResolution,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let mut section = div().w_full().flex().flex_col().gap(px(theme.spacing.xs)).child(
        div()
            .font_family(FONT_FAMILY_UI)
            .text_xs()
            .text_color(colors.success)
            .child(labels.request_section_matched),
    );

    for item in &res.matched {
        let kind_tag = match item.match_kind {
            RequestMatchKind::ExactPath => None,
            RequestMatchKind::CaseInsensitivePath => Some("CASE"),
            RequestMatchKind::DirectoryExpansion => Some("DIR"),
            RequestMatchKind::UniqueSuffix => Some("SUFFIX"),
        };

        let mut row = div()
            .w_full()
            .px(px(theme.spacing.md))
            .py(px(theme.spacing.xs))
            .rounded(px(theme.radius.sm))
            .bg(colors.bg_panel)
            .border_1()
            .border_color(colors.border)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(theme.spacing.sm))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.spacing.xs))
                    .child(render_icon(UiIcon::Check, 12.0, colors.success))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(FONT_FAMILY_MONO)
                            .text_xs()
                            .text_color(colors.text_primary)
                            .child(SharedString::from(item.rel_path.clone())),
                    ),
            );

        if let Some(tag) = kind_tag {
            row = row.child(Badge::new(tag, BadgeVariant::Accent).with_theme(theme));
        }
        section = section.child(row);
    }

    section
}

fn render_ambiguous_section(
    props: &ContextRequestModalProps,
    callbacks: &RequestModalCallbacks,
) -> impl IntoElement + use<> {
    let theme = props.theme;
    let colors = &theme.colors;
    let labels = props.labels;

    let mut section = div().w_full().flex().flex_col().gap(px(theme.spacing.xs)).child(
        div()
            .font_family(FONT_FAMILY_UI)
            .text_xs()
            .text_color(colors.warning)
            .child(labels.request_section_ambiguous),
    );

    for (q_idx, item) in props.resolution.ambiguous.iter().enumerate() {
        let selected_candidate = props.ambiguous_choices.get(&item.raw_query);
        let mut pills =
            div().w_full().flex().flex_row().flex_wrap().items_center().gap(px(theme.spacing.xs));

        for (c_idx, candidate) in item.candidates.iter().enumerate() {
            let is_chosen = selected_candidate.is_some_and(|c| c == candidate);
            let hover_bg = colors.bg_hover;
            let mut pill = div()
                .id(("ambig-cand", q_idx * 100 + c_idx))
                .px(px(theme.spacing.sm))
                .py(px(2.0))
                .rounded(px(theme.radius.sm))
                .border_1()
                .border_color(if is_chosen { colors.cyan } else { colors.border })
                .bg(if is_chosen { colors.badge_accent.bg } else { colors.bg_elevated })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .font_family(FONT_FAMILY_MONO)
                .text_xs()
                .text_color(if is_chosen { colors.text_primary } else { colors.text_secondary })
                .child(SharedString::from(candidate.clone()));

            if let Some(ref cb) = callbacks.toggle_ambiguous_choice {
                let cb_clone = Arc::clone(cb);
                let raw_q = item.raw_query.clone();
                let cand = candidate.clone();
                pill = pill.on_click(move |_ev, w, c| cb_clone(&raw_q, &cand, w, c));
            }
            pills = pills.child(pill);
        }

        section = section.child(
            div()
                .w_full()
                .p(px(theme.spacing.md))
                .rounded(px(theme.radius.sm))
                .bg(colors.bg_panel)
                .border_1()
                .border_color(colors.badge_warning.border)
                .flex()
                .flex_col()
                .gap(px(theme.spacing.xs))
                .child(
                    div()
                        .font_family(FONT_FAMILY_MONO)
                        .text_xs()
                        .text_color(colors.warning)
                        .child(SharedString::from(item.raw_query.clone())),
                )
                .child(pills),
        );
    }

    section
}

fn render_blocked_section(
    res: &ContextRequestResolution,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let mut section = div().w_full().flex().flex_col().gap(px(theme.spacing.xs)).child(
        div()
            .font_family(FONT_FAMILY_UI)
            .text_xs()
            .text_color(colors.danger)
            .child(labels.request_section_blocked),
    );

    for item in res.blocked_secrets.iter().chain(&res.blocked_sandbox) {
        section = section.child(
            div()
                .w_full()
                .px(px(theme.spacing.md))
                .py(px(theme.spacing.xs))
                .rounded(px(theme.radius.sm))
                .bg(colors.badge_danger.bg)
                .border_1()
                .border_color(colors.badge_danger.border)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.spacing.xs))
                .child(render_icon(UiIcon::Lock, 12.0, colors.danger))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(FONT_FAMILY_MONO)
                        .text_xs()
                        .text_color(colors.badge_danger.fg)
                        .child(SharedString::from(format!("{} — {}", item.raw_query, item.reason))),
                ),
        );
    }

    section
}

fn render_not_found_section(
    res: &ContextRequestResolution,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let mut section = div().w_full().flex().flex_col().gap(px(theme.spacing.xs)).child(
        div()
            .font_family(FONT_FAMILY_UI)
            .text_xs()
            .text_color(colors.text_muted)
            .child(labels.request_section_not_found),
    );

    for missing in &res.not_found {
        section = section.child(
            div()
                .w_full()
                .px(px(theme.spacing.md))
                .py(px(theme.spacing.xs))
                .rounded(px(theme.radius.sm))
                .bg(colors.bg_panel)
                .border_1()
                .border_color(colors.border)
                .font_family(FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(SharedString::from(missing.clone())),
        );
    }

    section
}

fn render_footer(
    props: &ContextRequestModalProps,
    callbacks: &RequestModalCallbacks,
) -> impl IntoElement + use<> {
    let theme = props.theme;
    let labels = props.labels;
    let can_apply = props.effective_target_count > 0;

    let mut select_only_btn =
        UiButton::new("request-modal-apply-only-btn", labels.request_btn_select_only)
            .icon(UiIcon::Check)
            .variant(ButtonVariant::Secondary)
            .disabled(!can_apply)
            .with_theme(theme);
    if let Some(ref cb) = callbacks.apply_only {
        let cb_clone = Arc::clone(cb);
        select_only_btn = select_only_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
    }

    let copy_label = if can_apply {
        format!("{} ({})", labels.request_btn_select_and_copy, props.effective_target_count)
    } else {
        labels.request_btn_select_and_copy.to_owned()
    };
    let mut select_copy_btn = UiButton::new("request-modal-apply-copy-btn", copy_label)
        .icon(UiIcon::Copy)
        .variant(ButtonVariant::CyanCta)
        .disabled(!can_apply)
        .with_theme(theme);
    if let Some(ref cb) = callbacks.apply_and_copy {
        let cb_clone = Arc::clone(cb);
        select_copy_btn = select_copy_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
    }

    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.sm))
        .child(select_only_btn)
        .child(select_copy_btn)
}
