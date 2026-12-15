use std::sync::Arc;

use gpui::{
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, px,
};

use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_vector_checkbox};

use super::{FileTreeComponent, TreeSortMode, TriState, render_search_box};

impl FileTreeComponent {
    pub(super) fn render_compact_tree_toolbar(&self) -> impl IntoElement + use<> {
        let theme = self.theme;
        let labels = self.labels;
        let colors = &theme.colors;
        let master_state = self.projection.master_check_state();
        let (check_background, check_border, check_foreground) = match master_state {
            TriState::Checked => (colors.badge_accent.bg, colors.cyan, colors.cyan),
            TriState::Indeterminate => (colors.badge_warning.bg, colors.warning, colors.warning),
            TriState::Unchecked => (colors.bg_elevated, colors.border_active, colors.text_muted),
        };

        let mut master_check = render_vector_checkbox(
            master_state == TriState::Checked,
            master_state == TriState::Indeterminate,
            16.0,
            check_background,
            check_border,
            check_foreground,
            theme.radius.sm,
        )
        .id("tree-master-checkbox")
        .cursor_pointer();

        if let Some(ref cb) = self.callbacks.master_toggle_all {
            let cb_clone = Arc::clone(cb);
            master_check = master_check.on_click(move |ev, w, c| cb_clone(ev, w, c));
        }

        let search_box = render_search_box(
            &self.search_query,
            self.search_focused,
            self.regex_mode_open,
            self.active_filters_count,
            labels,
            theme,
            &self.callbacks,
        );

        let is_heavy = self.sort_mode == TreeSortMode::TopHeavyFiles;
        let sort_text = if is_heavy {
            format!("{} ▾", labels.tree_sort_heavy)
        } else {
            format!("{} ▾", labels.tree_sort_az)
        };
        let mut sort_btn = UiButton::new("tree-sort-mode-btn", sort_text)
            .variant(ButtonVariant::Ghost)
            .with_theme(theme)
            .active(is_heavy);
        if let Some(ref cb) = self.callbacks.toggle_sort_mode {
            let cb_clone = Arc::clone(cb);
            sort_btn = sort_btn.on_click(move |ev, w, c| {
                c.stop_propagation();
                cb_clone(ev, w, c);
            });
        }

        let fold_icon =
            if self.all_collapsed { UiIcon::ChevronsUpDown } else { UiIcon::ChevronsDownUp };
        let mut fold_btn = UiButton::icon_only("tree-fold-all-btn", fold_icon)
            .variant(ButtonVariant::Ghost)
            .with_theme(theme)
            .active(self.all_collapsed);
        if let Some(ref cb) = self.callbacks.toggle_expand_collapse_all {
            let cb_clone = Arc::clone(cb);
            fold_btn = fold_btn.on_click(move |ev, w, c| {
                c.stop_propagation();
                cb_clone(ev, w, c);
            });
        }

        div()
            .w_full()
            .h(px(theme.layout.pane_header_height))
            .px(px(theme.spacing.lg))
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.bg_panel)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(theme.spacing.xs))
            .child(master_check)
            .child(search_box)
            .child(sort_btn)
            .child(fold_btn)
    }
}
