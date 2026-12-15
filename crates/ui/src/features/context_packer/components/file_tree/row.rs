use std::sync::Arc;

use gpui::{
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use core::shared_kernel::fs::file_kind::FileKind;

use crate::locale::UiLabels;
use crate::shared::primitives::badge::{Badge, BadgeVariant};
use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_icon, render_vector_checkbox};
use crate::theme::{ColorTokens, ThemeTokens, format_bytes_human};

use super::projection::{HEATMAP_HEAVY_BYTES, HEATMAP_WARN_BYTES};
use super::{
    CreateEntryKind, CreatingEntryState, FlatTreeNode, TreeCallbacks, TreeContextMenuState,
    TreeNodeKind, TreePathHandler, TriState,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tree_row(
    row_idx: usize,
    node: &FlatTreeNode,
    is_focused: bool,
    rename_draft: Option<&str>,
    size_opts: (bool, bool),
    auto_dep_depth: Option<u8>,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let (show_sizes, show_heatmap) = size_opts;
    let indent_px =
        f32::from(node.depth) * theme.layout.tree_indent_step + theme.layout.tree_indent_base;
    let (chevron_el, check_el, name_el) =
        build_tree_row_interactive_cells(row_idx, node, is_focused, rename_draft, theme, callbacks);
    let (leading_icon, count_chip, size_label, secret_unlock_btn) = render_node_metadata(
        row_idx,
        node,
        auto_dep_depth,
        labels,
        theme,
        callbacks.toggle_secret_unlock.clone(),
    );
    let hover_bg = colors.bg_hover;
    let row_bg =
        if is_focused || rename_draft.is_some() { colors.bg_elevated } else { colors.bg_panel };

    let size_color =
        if show_heatmap { node_size_heatmap_color(node, colors) } else { colors.text_muted };

    let mut right_group = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(theme.spacing.xs))
        .child(secret_unlock_btn);

    if show_sizes && rename_draft.is_none() {
        right_group = right_group.child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(size_color)
                .child(size_label),
        );
    }

    let path_for_ctx = node.path.clone();
    let is_dir_for_ctx = node.is_dir();
    let ctx_cb_opt = callbacks.open_context_menu.clone();

    let mut row_div = div()
        .w_full()
        .h(px(theme.layout.tree_row_height))
        .pl(px(indent_px))
        .pr(px(theme.spacing.lg))
        .bg(row_bg)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.sm))
        .overflow_hidden()
        .whitespace_nowrap()
        .hover(move |s| s.bg(hover_bg));

    if let Some(ctx_cb) = ctx_cb_opt {
        row_div = row_div.on_mouse_down(
            gpui::MouseButton::Right,
            move |ev: &gpui::MouseDownEvent, win, cx| {
                cx.stop_propagation();
                let x = ev.position.x / px(1.0);
                let y = ev.position.y / px(1.0);
                ctx_cb(&path_for_ctx, is_dir_for_ctx, x, y, win, cx);
            },
        );
    }

    row_div
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.spacing.xs))
                .overflow_hidden()
                .child(chevron_el)
                .child(check_el)
                .child(leading_icon)
                .child(name_el)
                .child(count_chip),
        )
        .child(right_group)
}

pub(super) fn render_inline_creating_row(
    creating: &CreatingEntryState,
    theme: &'static ThemeTokens,
) -> gpui::Div {
    let colors = &theme.colors;
    let icon = match creating.kind {
        CreateEntryKind::File => UiIcon::FileCode,
        CreateEntryKind::Folder => UiIcon::FolderOpen,
    };
    let prefix = if creating.parent_dir.is_empty() {
        "/".to_owned()
    } else {
        format!("{}/", creating.parent_dir)
    };

    div()
        .w_full()
        .h(px(26.0))
        .px(px(theme.spacing.lg))
        .bg(colors.bg_elevated)
        .border_b_1()
        .border_color(colors.cyan)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(theme.spacing.xs))
        .child(render_icon(icon, 13.0, colors.cyan))
        .child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(SharedString::from(prefix)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(60.0))
                .h(px(20.0))
                .px(px(theme.spacing.xs))
                .rounded(px(theme.radius.sm))
                .bg(colors.bg_app)
                .border_1()
                .border_color(colors.cyan)
                .flex()
                .items_center()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_primary)
                .child(SharedString::from(format!("{}▏", creating.draft_name))),
        )
        .child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child("↵ · Esc"),
        )
}

pub(super) fn render_tree_context_menu_overlay(
    menu: &TreeContextMenuState,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> gpui::AnyElement {
    let colors = &theme.colors;
    let parent_dir = if menu.is_dir {
        menu.target_path.clone()
    } else {
        menu.target_path.rsplit_once('/').map_or_else(String::new, |(p, _)| p.to_owned())
    };
    let parent_for_folder = parent_dir.clone();
    let target_ren = menu.target_path.clone();
    let target_del = menu.target_path.clone();

    let mut card = div()
        .id("tree-context-menu-card")
        .on_mouse_down(gpui::MouseButton::Left, |_ev, _win, cx| {
            cx.stop_propagation();
        })
        .on_click(|_ev, _win, cx| {
            cx.stop_propagation();
        })
        .w(px(210.0))
        .p(px(theme.spacing.xs))
        .rounded(px(theme.radius.md))
        .bg(colors.bg_elevated)
        .border_1()
        .border_color(colors.border_active)
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(render_ctx_menu_item(
            "ctx-menu-new-file",
            UiIcon::Plus,
            labels.ctx_menu_new_file,
            "",
            false,
            theme,
            callbacks.start_create_file.clone(),
            parent_dir,
        ))
        .child(render_ctx_menu_item(
            "ctx-menu-new-folder",
            UiIcon::FolderOpen,
            labels.ctx_menu_new_folder,
            "",
            false,
            theme,
            callbacks.start_create_folder.clone(),
            parent_for_folder,
        ));

    if !menu.target_path.is_empty() {
        card = card
            .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(colors.border))
            .child(render_ctx_menu_item(
                "ctx-menu-rename",
                UiIcon::Pencil,
                labels.ctx_menu_rename,
                "F2",
                false,
                theme,
                callbacks.start_rename_path.clone(),
                target_ren,
            ))
            .child(render_ctx_menu_item(
                "ctx-menu-delete",
                UiIcon::Trash,
                labels.ctx_menu_delete,
                "Del",
                true,
                theme,
                callbacks.delete_path.clone(),
                target_del,
            ));
    }

    let menu_x = (menu.x - 48.0).clamp(8.0, 220.0);
    let menu_y = (menu.y - 40.0).clamp(8.0, 480.0);

    let mut backdrop = div()
        .id("tree-context-menu-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(div().absolute().left(px(menu_x)).top(px(menu_y)).child(card));

    if let Some(ref close_cb) = callbacks.close_context_menu {
        let cb = Arc::clone(close_cb);
        backdrop = backdrop.on_click(move |ev, w, c| cb(ev, w, c));
    }

    backdrop.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_ctx_menu_item(
    id: &'static str,
    icon: UiIcon,
    label: &'static str,
    shortcut: &'static str,
    is_danger: bool,
    theme: &'static ThemeTokens,
    callback: Option<TreePathHandler>,
    target_arg: String,
) -> gpui::Stateful<gpui::Div> {
    let colors = &theme.colors;
    let hover_bg = colors.bg_hover;
    let fg = if is_danger { colors.danger } else { colors.text_primary };
    let icon_col = if is_danger { colors.danger } else { colors.text_secondary };

    let mut row = div()
        .id(id)
        .w_full()
        .h(px(26.0))
        .px(px(theme.spacing.sm))
        .rounded(px(theme.radius.sm))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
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
                .child(render_icon(icon, 13.0, icon_col))
                .child(
                    div()
                        .font_family(crate::theme::FONT_FAMILY_UI)
                        .text_xs()
                        .text_color(fg)
                        .child(label),
                ),
        )
        .child(
            div()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(shortcut),
        );

    if let Some(cb) = callback {
        row = row.on_click(move |_ev, win, cx| {
            cx.stop_propagation();
            cb(&target_arg, win, cx);
        });
    }
    row
}

fn build_tree_row_interactive_cells(
    row_idx: usize,
    node: &FlatTreeNode,
    is_focused: bool,
    rename_draft: Option<&str>,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> (gpui::Stateful<gpui::Div>, gpui::Stateful<gpui::Div>, gpui::Stateful<gpui::Div>) {
    let colors = &theme.colors;
    let is_dir = node.is_dir();
    let path_for_check = node.path.clone();
    let path_for_expand = node.path.clone();
    let path_for_label = node.path.clone();

    let (check_background, check_border, check_foreground) = match node.check_state {
        TriState::Checked => (colors.badge_accent.bg, colors.cyan, colors.cyan),
        TriState::Indeterminate => (colors.badge_warning.bg, colors.warning, colors.warning),
        TriState::Unchecked => (colors.bg_elevated, colors.border_active, colors.text_muted),
    };

    let mut chevron_el = div()
        .id(("tree-chevron", row_idx))
        .flex_shrink_0()
        .w(px(theme.layout.tree_chevron_width))
        .h(px(theme.layout.tree_chevron_width))
        .flex()
        .items_center()
        .justify_center();
    if is_dir {
        let chev_icon = if node.is_expanded { UiIcon::ChevronDown } else { UiIcon::ChevronRight };
        chevron_el = chevron_el.child(render_icon(chev_icon, 12.0, colors.text_muted));
        if let Some(ref expand_fn) = callbacks.toggle_expand {
            let cb = Arc::clone(expand_fn);
            chevron_el = chevron_el.cursor_pointer().on_click(move |_ev, win, cx| {
                cb(&path_for_expand, win, cx);
            });
        }
    }

    let mut check_el = render_vector_checkbox(
        node.check_state == TriState::Checked,
        node.check_state == TriState::Indeterminate,
        theme.layout.tree_checkbox_size,
        check_background,
        check_border,
        check_foreground,
        theme.radius.sm,
    )
    .id(("tree-check", row_idx))
    .cursor_pointer();
    if let Some(ref check_fn) = callbacks.toggle_check {
        let cb = Arc::clone(check_fn);
        check_el = check_el.on_click(move |_ev, win, cx| {
            cb(&path_for_check, is_dir, win, cx);
        });
    }

    if let Some(draft) = rename_draft {
        let rename_box = div()
            .id(("tree-inline-rename-cell", row_idx))
            .flex_1()
            .min_w(px(96.0))
            .h(px(20.0))
            .px(px(theme.spacing.xs))
            .rounded(px(theme.radius.sm))
            .border_1()
            .border_color(colors.cyan)
            .bg(colors.bg_app)
            .flex()
            .items_center()
            .font_family(crate::theme::FONT_FAMILY_MONO)
            .text_xs()
            .text_color(colors.text_primary)
            .child(SharedString::from(format!("{draft}▏")));
        return (chevron_el, check_el, rename_box);
    }

    let mut name_el = div()
        .id(("tree-label", row_idx))
        .overflow_hidden()
        .whitespace_nowrap()
        .cursor_pointer()
        .font_family(if is_dir {
            crate::theme::FONT_FAMILY_UI
        } else {
            crate::theme::FONT_FAMILY_MONO
        })
        .text_xs()
        .text_color(if is_dir || is_focused { colors.text_primary } else { colors.text_secondary })
        .child(SharedString::from(node.display_name.clone()));

    if is_dir {
        if let Some(ref folder_click_fn) = callbacks.click_folder_label {
            let cb = Arc::clone(folder_click_fn);
            name_el = name_el.on_click(move |_ev, win, cx| {
                cb(&path_for_label, win, cx);
            });
        } else if let Some(ref expand_fn) = callbacks.toggle_expand {
            let cb = Arc::clone(expand_fn);
            name_el = name_el.on_click(move |_ev, win, cx| {
                cb(&path_for_label, win, cx);
            });
        }
    } else if let Some(ref select_fn) = callbacks.select_file {
        let cb = Arc::clone(select_fn);
        name_el = name_el.on_click(move |_ev, win, cx| {
            cb(row_idx, &path_for_label, win, cx);
        });
    } else if let Some(ref check_fn) = callbacks.toggle_check {
        let cb = Arc::clone(check_fn);
        name_el = name_el.on_click(move |_ev, win, cx| {
            cb(&path_for_label, false, win, cx);
        });
    }

    (chevron_el, check_el, name_el)
}

fn render_node_metadata(
    row_idx: usize,
    node: &FlatTreeNode,
    auto_dep_depth: Option<u8>,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    on_secret: Option<TreePathHandler>,
) -> (gpui::AnyElement, gpui::AnyElement, SharedString, gpui::AnyElement) {
    let colors = &theme.colors;
    match &node.kind {
        TreeNodeKind::Directory { file_count, selected_count, size_bytes } => {
            let folder_icon = if node.is_expanded { UiIcon::FolderOpen } else { UiIcon::Folder };
            let folder_glyph =
                render_icon(folder_icon, 14.0, colors.text_secondary).into_any_element();
            let count_chip = div()
                .flex_shrink_0()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(colors.text_muted)
                .child(format!("{selected_count}/{file_count}"))
                .into_any_element();
            let size_str = SharedString::from(format_bytes_human(*size_bytes));
            (folder_glyph, count_chip, size_str, div().into_any_element())
        }
        TreeNodeKind::File { kind, size_bytes, is_secret_unlocked, .. } => {
            let dot_color = colors.color_for_file_kind(*kind);
            let file_icon = match kind {
                FileKind::Secret => {
                    if *is_secret_unlocked {
                        UiIcon::Unlock
                    } else {
                        UiIcon::Lock
                    }
                }
                FileKind::Documentation | FileKind::Configuration => UiIcon::FileText,
                FileKind::SourceCode | FileKind::Binary | FileKind::SymlinkSkipped => {
                    UiIcon::FileCode
                }
            };
            let file_dot = render_icon(file_icon, 13.0, dot_color).into_any_element();
            let tag_chip = match kind {
                FileKind::Secret => Badge::new(labels.tag_secret, BadgeVariant::Danger)
                    .with_theme(theme)
                    .into_any_element(),
                FileKind::Binary => Badge::new(labels.tag_binary, BadgeVariant::Warning)
                    .with_theme(theme)
                    .into_any_element(),
                FileKind::SymlinkSkipped => Badge::new(labels.tag_symlink, BadgeVariant::Neutral)
                    .with_theme(theme)
                    .into_any_element(),
                FileKind::SourceCode | FileKind::Configuration | FileKind::Documentation => {
                    if let Some(depth) = auto_dep_depth {
                        let dep_text = if depth > 1 {
                            format!("{}·{depth}", labels.tag_auto_dep)
                        } else {
                            labels.tag_auto_dep.to_owned()
                        };
                        Badge::new(dep_text, BadgeVariant::Accent)
                            .with_theme(theme)
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }
                }
            };
            let size_str = SharedString::from(format_bytes_human(*size_bytes));
            let secret_btn = if *kind == FileKind::Secret
                && let Some(secret_fn) = on_secret
            {
                let path_clone = node.path.clone();
                let label = if *is_secret_unlocked {
                    labels.secret_unlocked_session
                } else {
                    labels.secret_locked
                };
                UiButton::new(("secret-unlock", row_idx), label)
                    .variant(if *is_secret_unlocked {
                        ButtonVariant::Danger
                    } else {
                        ButtonVariant::Secondary
                    })
                    .with_theme(theme)
                    .on_click(move |_ev, win, cx| secret_fn(&path_clone, win, cx))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            (file_dot, tag_chip, size_str, secret_btn)
        }
    }
}

#[inline]
const fn node_size_heatmap_color(node: &FlatTreeNode, colors: &ColorTokens) -> gpui::Rgba {
    match node.kind {
        TreeNodeKind::Directory { .. } => colors.text_muted,
        TreeNodeKind::File { size_bytes, .. } => {
            if size_bytes > HEATMAP_HEAVY_BYTES {
                colors.kind_rust
            } else if size_bytes >= HEATMAP_WARN_BYTES {
                colors.warning
            } else {
                colors.text_muted
            }
        }
    }
}
