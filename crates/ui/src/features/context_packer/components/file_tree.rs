use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use core::shared_kernel::fs::file_kind::FileKind;
use gpui::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    div, px, uniform_list,
};

use crate::locale::UiLabels;
use crate::shared::primitives::button::{ButtonVariant, UiButton};
use crate::shared::primitives::icon::{UiIcon, render_icon};
use crate::theme::{ThemeTokens, active_theme};

use row::{render_inline_creating_row, render_tree_context_menu_overlay, render_tree_row};

mod projection;
mod row;
mod toolbar;

pub use projection::{FlatTreeProjection, TOP_HEAVY_FILES_LIMIT};

pub const MAX_VISIBLE_FILTER_CHIPS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickFilterChipKind {
    Extension(String),
    ExcludedFolder(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickFilterChip {
    pub label: String,
    pub active: bool,
    pub kind: QuickFilterChipKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateEntryKind {
    File,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatingEntryState {
    pub parent_dir: String,
    pub kind: CreateEntryKind,
    pub draft_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeContextMenuState {
    pub target_path: String,
    pub is_dir: bool,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TreeSortMode {
    #[default]
    AlphabeticalTree,
    TopHeavyFiles,
}

impl TreeSortMode {
    #[must_use]
    #[inline]
    pub const fn toggle(self) -> Self {
        match self {
            Self::AlphabeticalTree => Self::TopHeavyFiles,
            Self::TopHeavyFiles => Self::AlphabeticalTree,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriState {
    Checked,
    Unchecked,
    Indeterminate,
}

impl TriState {
    #[inline]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Checked => "[✓]",
            Self::Unchecked => "[ ]",
            Self::Indeterminate => "[-]",
        }
    }

    #[inline]
    pub const fn next_target_selection(self) -> bool {
        !matches!(self, Self::Checked)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeNodeKind {
    Directory { file_count: usize, selected_count: usize, size_bytes: u64 },
    File { kind: FileKind, size_bytes: u64, lock_reason: Option<String>, is_secret_unlocked: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatTreeNode {
    pub path: String,
    pub display_name: String,
    pub depth: u8,
    pub kind: TreeNodeKind,
    pub is_expanded: bool,
    pub check_state: TriState,
}

impl FlatTreeNode {
    #[inline]
    pub const fn is_dir(&self) -> bool {
        matches!(self.kind, TreeNodeKind::Directory { .. })
    }
}

pub type TreeNodeActionHandler = Arc<dyn Fn(&str, bool, &mut Window, &mut App) + 'static>;
pub type TreePathHandler = Arc<dyn Fn(&str, &mut Window, &mut App) + 'static>;
pub type TreeBulkActionHandler = Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
pub type TreeFileSelectHandler = Arc<dyn Fn(usize, &str, &mut Window, &mut App) + 'static>;
pub type TreeContextMenuHandler =
    Arc<dyn Fn(&str, bool, f32, f32, &mut Window, &mut App) + 'static>;

#[derive(Clone, Default)]
pub(super) struct TreeCallbacks {
    pub(super) toggle_check: Option<TreeNodeActionHandler>,
    pub(super) toggle_expand: Option<TreePathHandler>,
    pub(super) click_folder_label: Option<TreePathHandler>,
    pub(super) select_file: Option<TreeFileSelectHandler>,
    pub(super) toggle_secret_unlock: Option<TreePathHandler>,
    pub(super) open_context_menu: Option<TreeContextMenuHandler>,
    pub(super) close_context_menu: Option<TreeBulkActionHandler>,
    pub(super) start_create_file: Option<TreePathHandler>,
    pub(super) start_create_folder: Option<TreePathHandler>,
    pub(super) start_rename_path: Option<TreePathHandler>,
    pub(super) delete_path: Option<TreePathHandler>,
    pub(super) submit_rename: Option<TreeBulkActionHandler>,
    pub(super) cancel_rename: Option<TreeBulkActionHandler>,
    pub(super) master_toggle_all: Option<TreeBulkActionHandler>,
    pub(super) toggle_expand_collapse_all: Option<TreeBulkActionHandler>,
    pub(super) toggle_sort_mode: Option<TreeBulkActionHandler>,
    pub(super) toggle_regex_mode: Option<TreeBulkActionHandler>,
    pub(super) focus_search: Option<TreeBulkActionHandler>,
    pub(super) clear_search: Option<TreeBulkActionHandler>,
    pub(super) open_project: Option<TreeBulkActionHandler>,
}

#[derive(IntoElement)]
pub struct FileTreeComponent {
    pub(super) projection: FlatTreeProjection,
    pub(super) focused_index: Option<usize>,
    pub(super) context_menu: Option<TreeContextMenuState>,
    pub(super) creating_entry: Option<CreatingEntryState>,
    pub(super) renaming_target_and_draft: Option<(String, String)>,
    pub(super) show_file_sizes: bool,
    pub(super) show_size_heatmap: bool,
    pub(super) sort_mode: TreeSortMode,
    pub(super) search_query: String,
    pub(super) search_focused: bool,
    pub(super) regex_mode_open: bool,
    pub(super) active_filters_count: usize,
    pub(super) all_collapsed: bool,
    pub(super) labels: &'static UiLabels,
    pub(super) theme: &'static ThemeTokens,
    pub(super) scroll_handle: Option<UniformListScrollHandle>,
    pub(super) callbacks: TreeCallbacks,
}

impl fmt::Debug for FileTreeComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileTreeComponent")
            .field("projection", &self.projection)
            .field("search_query", &self.search_query)
            .finish_non_exhaustive()
    }
}

impl FileTreeComponent {
    #[inline]
    pub fn new(projection: FlatTreeProjection, labels: &'static UiLabels) -> Self {
        Self {
            projection,
            focused_index: None,
            context_menu: None,
            creating_entry: None,
            renaming_target_and_draft: None,
            show_file_sizes: true,
            show_size_heatmap: true,
            sort_mode: TreeSortMode::AlphabeticalTree,
            search_query: String::new(),
            search_focused: false,
            regex_mode_open: false,
            active_filters_count: 0,
            all_collapsed: false,
            labels,
            theme: active_theme(),
            scroll_handle: None,
            callbacks: TreeCallbacks::default(),
        }
    }

    #[must_use]
    #[inline]
    pub const fn with_size_display(mut self, show_sizes: bool, show_heatmap: bool) -> Self {
        self.show_file_sizes = show_sizes;
        self.show_size_heatmap = show_heatmap;
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_sort_mode(mut self, sort_mode: TreeSortMode) -> Self {
        self.sort_mode = sort_mode;
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_sort_mode(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_sort_mode = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_theme(mut self, theme: &'static ThemeTokens) -> Self {
        self.theme = theme;
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_focused_index(mut self, focused_index: Option<usize>) -> Self {
        self.focused_index = focused_index;
        self
    }

    #[must_use]
    #[inline]
    pub fn with_rename_state(mut self, target_and_draft: Option<(String, String)>) -> Self {
        self.renaming_target_and_draft = target_and_draft;
        self
    }

    #[must_use]
    #[inline]
    pub fn with_creating_state(mut self, creating: Option<CreatingEntryState>) -> Self {
        self.creating_entry = creating;
        self
    }

    #[must_use]
    #[inline]
    pub fn with_context_menu(mut self, menu: Option<TreeContextMenuState>) -> Self {
        self.context_menu = menu;
        self
    }

    #[must_use]
    pub fn on_context_menu(
        mut self,
        on_open: impl Fn(&str, bool, f32, f32, &mut Window, &mut App) + 'static,
        on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_click_folder_label: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.open_context_menu = Some(Arc::new(on_open));
        self.callbacks.close_context_menu = Some(Arc::new(on_close));
        self.callbacks.click_folder_label = Some(Arc::new(on_click_folder_label));
        self
    }

    #[must_use]
    pub fn on_create_operations(
        mut self,
        on_new_file: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_new_folder: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.start_create_file = Some(Arc::new(on_new_file));
        self.callbacks.start_create_folder = Some(Arc::new(on_new_folder));
        self
    }

    #[must_use]
    pub fn on_fs_operations(
        mut self,
        on_start_rename: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_delete_path: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_submit_rename: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_cancel_rename: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.start_rename_path = Some(Arc::new(on_start_rename));
        self.callbacks.delete_path = Some(Arc::new(on_delete_path));
        self.callbacks.submit_rename = Some(Arc::new(on_submit_rename));
        self.callbacks.cancel_rename = Some(Arc::new(on_cancel_rename));
        self
    }

    #[must_use]
    #[inline]
    pub fn with_search_state(mut self, query: String, focused: bool, all_collapsed: bool) -> Self {
        self.search_query = query;
        self.search_focused = focused;
        self.all_collapsed = all_collapsed;
        self
    }

    #[must_use]
    #[inline]
    pub const fn with_filter_modal_indicator(
        mut self,
        modal_open: bool,
        active_filters_count: usize,
    ) -> Self {
        self.regex_mode_open = modal_open;
        self.active_filters_count = active_filters_count;
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_regex_mode(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_regex_mode = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn track_scroll(mut self, handle: UniformListScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_check(
        mut self,
        handler: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_check = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_expand(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_expand = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_select_file(
        mut self,
        handler: impl Fn(usize, &str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.select_file = Some(Arc::new(handler));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_toggle_secret_unlock(
        mut self,
        handler: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.toggle_secret_unlock = Some(Arc::new(handler));
        self
    }

    #[must_use]
    pub fn with_compact_header_actions(
        mut self,
        on_master_toggle_all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_toggle_expand_collapse: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_focus_search: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_clear_search: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.master_toggle_all = Some(Arc::new(on_master_toggle_all));
        self.callbacks.toggle_expand_collapse_all = Some(Arc::new(on_toggle_expand_collapse));
        self.callbacks.focus_search = Some(Arc::new(on_focus_search));
        self.callbacks.clear_search = Some(Arc::new(on_clear_search));
        self
    }

    #[must_use]
    #[inline]
    pub fn on_open_project(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callbacks.open_project = Some(Arc::new(handler));
        self
    }
}

impl RenderOnce for FileTreeComponent {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let labels = self.labels;
        let nodes = self.projection.visible_nodes_arc();
        let item_count = nodes.len();

        let header = self.render_compact_tree_toolbar();
        let creating_row_opt =
            self.creating_entry.as_ref().map(|c| render_inline_creating_row(c, theme));

        if item_count == 0 && creating_row_opt.is_none() {
            let mut open_btn =
                UiButton::new("btn-empty-tree-open-project", labels.btn_open_folder_prompt)
                    .icon(UiIcon::FolderOpen)
                    .variant(ButtonVariant::Primary)
                    .with_theme(theme);
            if let Some(ref cb) = self.callbacks.open_project {
                let cb_clone = Arc::clone(cb);
                open_btn = open_btn.on_click(move |ev, w, c| cb_clone(ev, w, c));
            }

            return div()
                .size_full()
                .flex()
                .flex_col()
                .bg(theme.colors.bg_panel)
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(theme.spacing.md))
                        .p(px(theme.spacing.xxl))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.colors.text_secondary)
                                .child(labels.empty_project_hint),
                        )
                        .child(open_btn),
                )
                .into_any_element();
        }

        let ctx_menu_overlay = self
            .context_menu
            .as_ref()
            .map(|m| render_tree_context_menu_overlay(m, labels, theme, &self.callbacks));
        let root_ctx_cb = self.callbacks.open_context_menu.clone();
        let auto_dep_depths = self.projection.auto_dep_depths_arc();
        let callbacks = self.callbacks;
        let focused_index = self.focused_index;
        let renaming_state = self.renaming_target_and_draft;
        let show_sizes = self.show_file_sizes;
        let show_heatmap = self.show_size_heatmap;
        let list = uniform_list(
            "context-packer-file-tree",
            item_count,
            move |range: Range<usize>, _window: &mut Window, _cx: &mut App| {
                let mut rows = Vec::with_capacity(range.len());
                for row_idx in range {
                    if let Some(node) = nodes.get(row_idx) {
                        let is_focused = focused_index == Some(row_idx);
                        let row_rename_draft = renaming_state
                            .as_ref()
                            .filter(|(target, _)| target == &node.path)
                            .map(|(_, draft)| draft.as_str());
                        let dep_depth = auto_dep_depths.get(row_idx).copied().flatten();
                        rows.push(render_tree_row(
                            row_idx,
                            node,
                            is_focused,
                            row_rename_draft,
                            (show_sizes, show_heatmap),
                            dep_depth,
                            labels,
                            theme,
                            &callbacks,
                        ));
                    }
                }
                rows
            },
        )
        .size_full();

        let tracked =
            if let Some(handle) = self.scroll_handle { list.track_scroll(handle) } else { list };

        let mut tree_body = div().flex_1().overflow_hidden().child(tracked);
        if let Some(cb) = root_ctx_cb {
            tree_body = tree_body.on_mouse_down(
                gpui::MouseButton::Right,
                move |ev: &gpui::MouseDownEvent, win, cx| {
                    let x = ev.position.x / px(1.0);
                    let y = ev.position.y / px(1.0);
                    cb("", true, x, y, win, cx);
                },
            );
        }

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.bg_panel)
            .overflow_hidden()
            .child(header)
            .children(creating_row_opt)
            .child(tree_body)
            .children(ctx_menu_overlay)
            .into_any_element()
    }
}

fn render_search_box(
    search_query: &str,
    search_focused: bool,
    regex_mode_open: bool,
    active_filters_count: usize,
    labels: &'static UiLabels,
    theme: &'static ThemeTokens,
    callbacks: &TreeCallbacks,
) -> impl IntoElement + use<> {
    let colors = &theme.colors;
    let has_query = !search_query.is_empty();
    let placeholder = labels.tree_filter_placeholder;
    let search_display = if search_focused && has_query {
        SharedString::from(format!("{search_query}▏"))
    } else if has_query {
        SharedString::from(search_query.to_owned())
    } else if search_focused {
        SharedString::from(format!("▏{placeholder}"))
    } else {
        SharedString::from(placeholder)
    };

    let mut right_controls = div().flex().flex_row().items_center().gap(px(theme.spacing.xs));

    if has_query || search_focused {
        let mut clear_btn = div()
            .id("tree-search-clear-btn")
            .p(px(2.0))
            .rounded(px(theme.radius.sm))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .child(render_icon(UiIcon::X, 12.0, colors.text_secondary));
        if let Some(ref cb) = callbacks.clear_search {
            let cb_clone = Arc::clone(cb);
            clear_btn = clear_btn.on_click(move |ev, w, c| {
                c.stop_propagation();
                cb_clone(ev, w, c);
            });
        }
        right_controls = right_controls.child(clear_btn);
    }

    let is_regex_active = regex_mode_open || active_filters_count > 0;
    let hover_bg = colors.bg_hover;
    let regex_label = if active_filters_count > 0 {
        SharedString::from(format!(".* {active_filters_count}"))
    } else {
        SharedString::from(".*")
    };

    let mut regex_btn = div()
        .id("tree-search-regex-btn")
        .h(px(20.0))
        .px(px(4.0))
        .rounded(px(theme.radius.sm))
        .border_1()
        .border_color(if is_regex_active { colors.cyan } else { colors.border })
        .bg(if is_regex_active { colors.badge_accent.bg } else { colors.bg_panel })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .font_family(crate::theme::FONT_FAMILY_MONO)
        .text_xs()
        .text_color(if is_regex_active { colors.cyan } else { colors.text_muted })
        .child(regex_label);

    if let Some(ref cb) = callbacks.toggle_regex_mode {
        let cb_clone = Arc::clone(cb);
        regex_btn = regex_btn.on_click(move |ev, w, c| {
            c.stop_propagation();
            cb_clone(ev, w, c);
        });
    }
    right_controls = right_controls.child(regex_btn);

    let mut search_box = div()
        .id("tree-interactive-search-box")
        .flex_1()
        .min_w(px(0.0))
        .h(px(theme.layout.control_height))
        .px(px(theme.spacing.md))
        .rounded(px(theme.radius.md))
        .border_1()
        .border_color(if search_focused { colors.cyan } else { colors.border })
        .bg(colors.bg_elevated)
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(theme.spacing.xs))
        .child(render_icon(
            UiIcon::Search,
            13.0,
            if search_focused { colors.cyan } else { colors.text_muted },
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(crate::theme::FONT_FAMILY_MONO)
                .text_xs()
                .text_color(if has_query || search_focused {
                    colors.text_primary
                } else {
                    colors.text_muted
                })
                .child(search_display),
        )
        .child(right_controls);

    if let Some(ref cb) = callbacks.focus_search {
        let cb_clone = Arc::clone(cb);
        search_box = search_box.on_click(move |ev, w, c| {
            c.stop_propagation();
            cb_clone(ev, w, c);
        });
    }

    search_box
}
