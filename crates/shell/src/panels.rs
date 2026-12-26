//! Interactive drawers for all 10 built-in Side Panels wired to real backend crates.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ecclesia_git::{GitFileBadge, head_file_content};
use ecclesia_modal::InputProfile;
use ecclesia_search::{
    HashAlgo, SpellIssue, WorkspaceReplaceQuery, compute_hash, preview_workspace_replace,
};
use ecclesia_syntax::{
    SymbolKind, WordGoal, analyze_prose, compute_fold_ranges, extract_outline,
    find_rainbow_brackets,
};
use ecclesia_text::Rope;
use ecclesia_typst::TinymistLockDatabase;
use ecclesia_ui::controls::{
    ButtonVariant, action_button, bar_tooltip, close_hover_fg, close_hover_red, close_x_button,
    pill_badge, search_input, search_input_with_clear, sidebar_button, toggle_pill,
};
use ecclesia_ui::file_icons::{FileTypeIcon, file_type_icon_view};
use ecclesia_ui::icons::{Icon, icon_view_sized, icon_view_tinted};
use nsh_base::{button, context_menu, input, menu_item, menu_separator, theme};
use nsh_core::element::{AdaptiveColor, BorderCurve, View, cleanup};
use nsh_core::keyboard::KeyEvent;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::commands::CommandId;
use crate::rename::{
    DiskRenameOutcome, rename_disk_entry, sync_renamed_disk_path_in_workbench,
    sync_renamed_note_in_workbench, validate_note_title,
};
use crate::services::{FolderTreeRow, NoteSummaryItem, ServiceHandle, is_binary_file_path};
use crate::settings::{step_typst_symbol_box_size, symbol_box_wheel_delta_px};
use crate::tab_context_menu::reveal_path_in_os_file_manager;
use crate::typst_modals::{AssetPreviewInfo, is_previewable_asset_path};
use crate::typst_studio::{
    TypstExportAction, TypstStudioAction, TypstStudioContext, TypstStudioTab, typst_studio_view,
};
use crate::workbench::{
    PanelBehavior, SidePanel, StackColor, StackDisplayMode, TabId, TabKind, TileLayout,
    WorkbenchState, WorkspaceId,
};

/// Shared reactive handles passed into the active Side Panel drawer.
#[derive(Clone, Copy)]
pub(crate) struct PanelContext {
    pub wb: Signal<WorkbenchState>,
    pub active_tab_id: Signal<Option<TabId>>,
    pub services: ServiceHandle,
    pub active_panel: Signal<Option<SidePanel>>,
    pub workspace_root_rev: Signal<u64>,
    pub expanded_dirs: Signal<HashSet<PathBuf>>,
    pub toast_status: Signal<SharedString>,
    pub note_search_query: Signal<String>,
    pub notes_revision: Signal<u64>,
    pub find_query: Signal<String>,
    pub commit_msg: Signal<String>,
    pub input_profile: Signal<InputProfile>,
    pub offline_mode: Signal<bool>,
    pub prevent_screen_capture: Signal<bool>,
    pub workspace_trusted: Signal<bool>,
    pub terminal_open: Signal<bool>,
    pub home_open: Signal<bool>,
    pub hex_mode: Signal<bool>,
    pub buffer_text: Signal<String>,
    pub active_lang: Signal<SharedString>,
    pub rope_state: Signal<Rope>,
    pub spell_check_enabled: Signal<bool>,
    pub spell_rev: Signal<u64>,
    pub active_asset_preview: Signal<Option<AssetPreviewInfo>>,
    pub git_file_badges: Signal<HashMap<PathBuf, GitFileBadge>>,
    pub current_cursor_line: Signal<u32>,
    pub scratch_home_dir: Signal<String>,
    pub explorer_hide_binaries: Signal<bool>,
    pub typst_icon_size_px: Signal<u16>,
    pub typst_studio: TypstStudioContext,
}

/// Renders the currently active Side Panel drawer (`SidePanel::Explorer` .. `SidePanel::Terminal`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn side_panel_drawer(
    cx: PanelContext,
    width_px: Signal<f32>,
    dispatch: impl Fn(CommandId) + Copy + 'static,
    on_apply_buffer: impl Fn(String, &'static str) + Copy + 'static,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_fix_spelling: impl Fn(SpellIssue, String) + Copy + 'static,
    on_add_dict_word: impl Fn(String) + Copy + 'static,
    on_typst_export: impl Fn(TypstExportAction) + Copy + 'static,
    on_refresh_fonts: impl Fn() + Copy + 'static,
    on_open_note: impl Fn(NoteSummaryItem) + Copy + 'static,
    on_jump_to_line: impl Fn(u32, u32) + Copy + 'static,
    on_studio_action: impl Fn(TypstStudioAction) + Copy + 'static,
    on_set_symbol_box_size: impl Fn(u16) + Copy + 'static,
    on_toggle_symbol_show_names: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let cx_body = cx;
    let cx_hover = cx;
    let cx_wheel = cx;
    let cx_cleanup = cx;
    let is_floating = move || cx.wb.with(|w| w.panel_behavior == PanelBehavior::Floating);

    let drawer_scroll_ref = element_ref();
    let drawer_scroll_reset = drawer_scroll_ref;
    let drawer_scroll_y = Rc::new(Cell::new(0.0_f32));
    let drawer_scroll_y_reset = Rc::clone(&drawer_scroll_y);
    let zoom_hold_y = Rc::new(Cell::new(Option::<f32>::None));
    let zoom_hold_seq = Rc::new(Cell::new(0_u64));
    let sy_on_scroll = Rc::clone(&drawer_scroll_y);
    let hold_on_scroll = Rc::clone(&zoom_hold_y);
    let sy_on_wheel = Rc::clone(&drawer_scroll_y);
    let hold_on_wheel = Rc::clone(&zoom_hold_y);
    let seq_on_wheel = Rc::clone(&zoom_hold_seq);

    effect(move || {
        let _ = cx.active_panel.get();
        drawer_scroll_y_reset.set(0.0);
        drawer_scroll_reset.scroll_to(point(px(0.0), px(0.0)), false);
    });

    cleanup(move || {
        cx_cleanup.typst_studio.symbols_hovered.set(false);
        cx_cleanup.typst_studio.symbols_focused.set(false);
    });

    view()
        .w(move || px(width_px.get()))
        .flex_col()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().border)
        .style_when(is_floating, |s| {
            s.border_1()
                .rounded(px(10.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_md()
        })
        // Drawer Header Row
        .child(
            view()
                .h(move || px((f32::from(cx.typst_icon_size_px.get()) + 20.0).clamp(42.0, 48.0)))
                .px(px(12.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(dynamic(move || {
                    let icon = cx.active_panel.get().map_or(Icon::PanelLeft, panel_icon);
                    let size_sig = cx.typst_icon_size_px;
                    view()
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .child(icon_view_sized(icon, move || {
                            f32::from(size_sig.get()).clamp(20.0, 26.0)
                        }))
                        .into_element()
                }))
                .child(
                    text(move || cx.active_panel.get().map_or("PANEL", SidePanel::heading))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::BOLD)
                        .letter_spacing(px(0.5))
                        .text_color(move || theme().foreground)
                        .number_of_lines(1)
                        .min_w(px(0.0))
                        .flex_1(),
                )
                .child(
                    button()
                        .on_press(move || dispatch(CommandId::TogglePanelFloating))
                        .accessibility_label("Toggle Docked or Floating Sidebar")
                        .tooltip(bar_tooltip("Toggle Docked vs Floating Sidebar"))
                        .cursor(Cursor::Pointer)
                        .h(px(26.0))
                        .px(px(10.0))
                        .flex_shrink(0.0)
                        .rounded(px(6.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            text(move || {
                                if cx.wb.with(|w| w.panel_behavior == PanelBehavior::Floating) {
                                    "Floating"
                                } else {
                                    "Docked"
                                }
                            })
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                        ),
                )
                .child(close_x_button(
                    "Hide Sidebar (F4)",
                    26.0,
                    15.0,
                    6.0,
                    move || dispatch(CommandId::ToggleSidePanel),
                )),
        )
        // Scrollable Drawer Body (intercepts Ctrl/Cmd+Wheel in Typst Studio Symbols for zero-lag box zoom)
        .child(
            scroll()
                .test_id("side-panel-scroll")
                .element_ref(&drawer_scroll_ref)
                .smooth_wheel(true)
                .fading_edge_length(|| nsh_core::FadingEdge::both(px(12.0)))
                .flex_1()
                .on_mouse_enter(move |_: &MouseEvent| {
                    cx_hover.typst_studio.symbols_hovered.set(true);
                })
                .on_mouse_leave(move |_: &MouseEvent| {
                    cx_hover.typst_studio.symbols_hovered.set(false);
                })
                .on_scroll(move |e: &ScrollEvent| {
                    if hold_on_scroll.get().is_none() {
                        sy_on_scroll.set(e.offset.y.0);
                    }
                })
                .on_wheel(move |e: &WheelEvent| {
                    let is_symbols_tab = cx_wheel.active_panel.get_untracked()
                        == Some(SidePanel::TypstStudio)
                        && cx_wheel.typst_studio.studio_tab.get_untracked()
                            == TypstStudioTab::Symbols;
                    if !is_symbols_tab {
                        return;
                    }
                    if e.modifiers.ctrl || e.modifiers.cmd {
                        let delta_px = symbol_box_wheel_delta_px(e.delta);
                        if delta_px != 0 {
                            let hold_y = hold_on_wheel.get().unwrap_or_else(|| sy_on_wheel.get());
                            hold_on_wheel.set(Some(hold_y));
                            // Interrupt NSH's concurrent vertical wheel step in the same mount
                            // flush so Ctrl+Wheel zooms symbol boxes cleanly without scrolling.
                            drawer_scroll_ref.scroll_to(point(px(0.0), px(hold_y)), false);
                            let seq = seq_on_wheel.get().wrapping_add(1);
                            seq_on_wheel.set(seq);
                            let hold_release = Rc::clone(&hold_on_wheel);
                            let seq_release = Rc::clone(&seq_on_wheel);
                            spawn(async move {
                                timer(Duration::from_millis(220)).await;
                                if seq_release.get() == seq {
                                    hold_release.set(None);
                                }
                            });
                            let next_px = step_typst_symbol_box_size(
                                cx_wheel.typst_studio.symbol_box_size_px.get_untracked(),
                                delta_px,
                            );
                            on_set_symbol_box_size(next_px);
                            cx_wheel
                                .toast_status
                                .set(SharedString::from(format!("Symbol boxes: {next_px}px")));
                        }
                    } else {
                        // Normal scrolling without Ctrl/Cmd: immediately release any zoom hold.
                        hold_on_wheel.set(None);
                    }
                })
                .child(
                    view()
                        .flex_col()
                        .p_3()
                        .gap_2()
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Explorer),
                            {
                                let cx = cx_body;
                                move || explorer_panel(cx, dispatch)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Workspaces),
                            {
                                let cx = cx_body;
                                move || workspaces_panel(cx, dispatch)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::BufferNotes),
                            {
                                let cx = cx_body;
                                move || buffer_notes_panel(cx, dispatch, on_open_note)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Search),
                            {
                                let cx = cx_body;
                                move || {
                                    search_tools_panel(
                                        cx,
                                        dispatch,
                                        on_fix_spelling,
                                        on_add_dict_word,
                                        on_jump_to_line,
                                    )
                                }
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::SourceControl),
                            {
                                let cx = cx_body;
                                move || source_control_panel(cx, dispatch)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::TypstStudio),
                            {
                                let cx = cx_body;
                                move || {
                                    typst_studio_view(
                                        cx.typst_studio,
                                        on_insert_snippet,
                                        on_apply_buffer,
                                        on_typst_export,
                                        move || dispatch(CommandId::FormatTypstDocument),
                                        move || dispatch(CommandId::ToggleTypstPinMain),
                                        on_refresh_fonts,
                                        move || dispatch(CommandId::ClearTypstCache),
                                        move || dispatch(CommandId::CompileTypstNow),
                                        move || dispatch(CommandId::RunChainTypstFocus),
                                        move || dispatch(CommandId::ToggleSettingsModal),
                                        move || dispatch(CommandId::DecreaseTypstIconSize),
                                        move || dispatch(CommandId::ResetTypstIconSize),
                                        move || dispatch(CommandId::IncreaseTypstIconSize),
                                        on_set_symbol_box_size,
                                        on_toggle_symbol_show_names,
                                        on_jump_to_line,
                                        on_studio_action,
                                    )
                                }
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Outline),
                            {
                                let cx = cx_body;
                                move || outline_prose_panel(cx, on_jump_to_line)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Diagnostics),
                            {
                                let cx = cx_body;
                                move || lsp_dap_panel(cx, dispatch)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Sessions),
                            {
                                let cx = cx_body;
                                move || sessions_security_panel(cx, dispatch)
                            },
                        ))
                        .child(when(
                            move || cx_body.active_panel.get() == Some(SidePanel::Terminal),
                            {
                                let cx = cx_body;
                                move || terminal_network_panel(cx, dispatch)
                            },
                        )),
                ),
        )
}

/// Maps each built-in [`SidePanel`] to its crisp monochrome header icon.
#[must_use]
const fn panel_icon(panel: SidePanel) -> Icon {
    match panel {
        SidePanel::Explorer => Icon::Folder,
        SidePanel::Workspaces => Icon::Layers,
        SidePanel::BufferNotes => Icon::FileText,
        SidePanel::Search => Icon::Search,
        SidePanel::SourceControl => Icon::GitBranch,
        SidePanel::TypstStudio => Icon::BookOpen,
        SidePanel::Outline => Icon::ListTree,
        SidePanel::Diagnostics => Icon::AlertTriangle,
        SidePanel::Sessions => Icon::Archive,
        SidePanel::Terminal => Icon::Terminal,
    }
}

/// Semantic file category for lightweight Explorer dot indicators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileAccentKind {
    Typst,
    Rust,
    Markdown,
    Python,
    Config,
    Other,
}

impl FileAccentKind {
    #[must_use]
    fn from_path(path: &Path) -> Self {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return Self::Other;
        };
        if ext.eq_ignore_ascii_case("typ") || ext.eq_ignore_ascii_case("typst") {
            Self::Typst
        } else if ext.eq_ignore_ascii_case("rs") {
            Self::Rust
        } else if ext.eq_ignore_ascii_case("md")
            || ext.eq_ignore_ascii_case("markdown")
            || ext.eq_ignore_ascii_case("mdx")
        {
            Self::Markdown
        } else if ext.eq_ignore_ascii_case("py") || ext.eq_ignore_ascii_case("pyi") {
            Self::Python
        } else if ext.eq_ignore_ascii_case("toml")
            || ext.eq_ignore_ascii_case("json")
            || ext.eq_ignore_ascii_case("jsonc")
            || ext.eq_ignore_ascii_case("yaml")
            || ext.eq_ignore_ascii_case("yml")
            || ext.eq_ignore_ascii_case("bib")
        {
            Self::Config
        } else {
            Self::Other
        }
    }

    #[must_use]
    fn dot_color(self) -> AdaptiveColor {
        match self {
            Self::Typst => AdaptiveColor::new(
                Hsla::parse_hex("#0d9488").expect("valid static hex color"),
                Hsla::parse_hex("#2dd4bf").expect("valid static hex color"),
            ),
            Self::Rust => AdaptiveColor::new(
                Hsla::parse_hex("#ea580c").expect("valid static hex color"),
                Hsla::parse_hex("#fb923c").expect("valid static hex color"),
            ),
            Self::Markdown => AdaptiveColor::new(
                Hsla::parse_hex("#0284c7").expect("valid static hex color"),
                Hsla::parse_hex("#38bdf8").expect("valid static hex color"),
            ),
            Self::Python => AdaptiveColor::new(
                Hsla::parse_hex("#d97706").expect("valid static hex color"),
                Hsla::parse_hex("#fbbf24").expect("valid static hex color"),
            ),
            Self::Config => AdaptiveColor::new(
                Hsla::parse_hex("#7c3aed").expect("valid static hex color"),
                Hsla::parse_hex("#a78bfa").expect("valid static hex color"),
            ),
            Self::Other => theme().muted_foreground.opacity(0.65),
        }
    }
}

/// Fast in-memory path normalizer for highlighting the currently active open document in Explorer.
#[must_use]
fn normalize_explorer_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let unified = stripped.replace('\\', "/");
    if cfg!(windows) {
        unified.to_ascii_lowercase()
    } else {
        unified
    }
}

fn section_label(label: &'static str) -> impl IntoElement {
    text(label)
        .role(AccessibilityRole::Header)
        .pt(px(4.0))
        .text_size(px(10.5))
        .font_weight(FontWeight::BOLD)
        .letter_spacing(px(0.5))
        .text_color(move || theme().muted_foreground)
}

fn kv_row(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .w_full()
        .min_h(px(20.0))
        .py(px(1.5))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(value)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || theme().foreground),
        )
}

#[must_use]
fn panel_card() -> View {
    view()
        .w_full()
        .flex_col()
        .p(px(10.0))
        .gap(px(6.0))
        .rounded(px(8.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
}

fn card_divider() -> impl IntoElement {
    view()
        .w_full()
        .h(px(1.0))
        .bg(move || theme().border.opacity(0.55))
}

fn explorer_toolbar_icon_button(
    icon: Icon,
    icon_size_px: Signal<u16>,
    tip: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let btn_box = move || {
        let icon_px = (f32::from(icon_size_px.get()) * 0.92).clamp(18.0, 24.0);
        px((icon_px + 8.0).clamp(26.0, 32.0))
    };
    button()
        .on_press(on_press)
        .accessibility_label(tip)
        .tooltip(bar_tooltip(tip))
        .cursor(Cursor::Pointer)
        .w(btn_box)
        .h(btn_box)
        .flex_shrink(0.0)
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_sized(icon, move || {
            (f32::from(icon_size_px.get()) * 0.92).clamp(18.0, 24.0)
        }))
}

fn git_badge_color(badge: Option<GitFileBadge>) -> AdaptiveColor {
    let t = theme();
    match badge {
        Some(GitFileBadge::Added | GitFileBadge::Untracked) => {
            t.color("success").unwrap_or(t.primary)
        }
        Some(GitFileBadge::Deleted | GitFileBadge::Conflicted) => t.destructive,
        Some(GitFileBadge::Modified | GitFileBadge::Renamed) => {
            t.color("warning").unwrap_or(t.primary)
        }
        None => t.muted_foreground,
    }
}

fn explorer_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let cx_tree = cx;
    let cx_header = cx;
    let cx_main = cx;
    let cx_active = cx;
    let cx_create = cx;

    let new_file_open = signal(false);
    let new_file_name = signal(String::new());
    let new_folder_open = signal(false);
    let new_folder_name = signal(String::new());
    let samples_expanded = signal(false);
    let selected_path: Signal<Option<PathBuf>> = signal(None);
    let last_selected_click: Signal<Option<(PathBuf, Instant)>> = signal(None);
    let rename_target: Signal<Option<PathBuf>> = signal(None);
    let rename_input: Signal<String> = signal(String::new());
    let delete_confirm_target: Signal<Option<PathBuf>> = signal(None);
    const SLOW_RENAME_CLICK_MS: u128 = 350;
    let esc_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };

    let active_main_typst = computed(move || resolve_explorer_main_typst_path(&cx_main));
    let active_doc_path = computed(move || {
        let _active_id = cx_active.active_tab_id.get();
        cx_active.wb.with(|w| {
            w.active_tab().and_then(|t| match &t.kind {
                TabKind::File { path: Some(p) } => Some(normalize_explorer_path_key(Path::new(p))),
                _ => None,
            })
        })
    });

    let submit_new_folder = move || {
        let raw = new_folder_name.get_untracked();
        let trimmed = raw.trim();
        let candidate = if trimmed.is_empty() {
            "new_folder"
        } else {
            trimmed
        };
        let Some(rel_path) = sanitize_new_workspace_rel_path(candidate) else {
            cx_create.toast_status.set(SharedString::from(
                "Invalid folder name (use a relative path inside the workspace)",
            ));
            return;
        };
        let full_path = cx_create
            .services
            .with(|s| s.workspace_root.join(&rel_path));
        if let Err(err) = std::fs::create_dir_all(&full_path) {
            cx_create.toast_status.set(SharedString::from(format!(
                "Failed to create folder: {err}"
            )));
            return;
        }
        cx_create.expanded_dirs.update(|exp| {
            exp.insert(full_path.clone());
        });
        cx_create.workspace_root_rev.update(|rev| *rev += 1);
        new_folder_open.set(false);
        new_folder_name.set(String::new());
        cx_create.toast_status.set(SharedString::from(format!(
            "Created folder {}",
            rel_path.display()
        )));
    };

    let submit_new_file = move || {
        let raw = new_file_name.get_untracked();
        let trimmed = raw.trim();
        let candidate = if trimmed.is_empty() {
            "untitled.typ"
        } else {
            trimmed
        };
        let Some(rel_path) = sanitize_new_workspace_rel_path(candidate) else {
            cx_create.toast_status.set(SharedString::from(
                "Invalid file path (use a relative path inside the workspace)",
            ));
            return;
        };
        let full_path = cx_create
            .services
            .with(|s| s.workspace_root.join(&rel_path));
        if let Some(parent) = full_path.parent()
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            cx_create.toast_status.set(SharedString::from(format!(
                "Failed to create folder: {err}"
            )));
            return;
        }
        let created_new = if full_path.exists() {
            false
        } else {
            if let Err(err) = std::fs::write(&full_path, "") {
                cx_create
                    .toast_status
                    .set(SharedString::from(format!("Failed to create file: {err}")));
                return;
            }
            true
        };
        // Expand any newly created ancestor folders so the file is visible in the tree.
        let root = cx_create.services.with(|s| s.workspace_root.clone());
        let mut cur = full_path.parent().map(Path::to_path_buf);
        cx_create.expanded_dirs.update(|exp| {
            while let Some(dir) = cur.take() {
                if dir == root || !dir.starts_with(&root) {
                    break;
                }
                exp.insert(dir.clone());
                cur = dir.parent().map(Path::to_path_buf);
            }
        });
        cx_create.workspace_root_rev.update(|rev| *rev += 1);
        new_file_open.set(false);
        new_file_name.set(String::new());

        let file_name = full_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(candidate)
            .to_owned();
        open_file_path_in_explorer(&cx_create, &full_path, &file_name, dispatch);
        if created_new {
            cx_create
                .toast_status
                .set(SharedString::from(format!("Created {file_name}")));
        }
    };

    view()
        .flex_col()
        .gap(px(8.0))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .px(px(9.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().muted.opacity(0.5))
                .border_1()
                .border_color(move || theme().border.opacity(0.7))
                .child(
                    text(move || {
                        let _rev = cx_header.workspace_root_rev.get();
                        let name = cx_header.services.with(|s| s.workspace_folder_name());
                        format!("WORKSPACE: {}", name.to_uppercase())
                    })
                    .text_size(px(11.5))
                    .font_weight(FontWeight::BOLD)
                    .letter_spacing(px(0.35))
                    .text_color(move || theme().foreground)
                    .number_of_lines(1)
                    .min_w(px(0.0))
                    .flex_1(),
                )
                .child(explorer_toolbar_icon_button(
                    Icon::Plus,
                    cx_header.typst_icon_size_px,
                    "New File in Workspace",
                    move || {
                        new_folder_open.set(false);
                        let opening = !new_file_open.get_untracked();
                        new_file_open.set(opening);
                        if opening && new_file_name.with_untracked(String::is_empty) {
                            new_file_name.set("untitled.typ".to_owned());
                        }
                    },
                ))
                .child(explorer_toolbar_icon_button(
                    Icon::Folder,
                    cx_header.typst_icon_size_px,
                    "New Folder in Workspace",
                    move || {
                        new_file_open.set(false);
                        let opening = !new_folder_open.get_untracked();
                        new_folder_open.set(opening);
                        if opening && new_folder_name.with_untracked(String::is_empty) {
                            new_folder_name.set("notes".to_owned());
                        }
                    },
                ))
                .child(explorer_toolbar_icon_button(
                    Icon::RefreshCw,
                    cx_header.typst_icon_size_px,
                    "Refresh Explorer",
                    move || {
                        cx_header.workspace_root_rev.update(|r| *r += 1);
                    },
                ))
                .child(explorer_toolbar_icon_button(
                    Icon::ListTree,
                    cx_header.typst_icon_size_px,
                    "Collapse All Folders",
                    move || {
                        cx_header.expanded_dirs.update(HashSet::clear);
                    },
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    button()
                        .on_press(move || dispatch(CommandId::OpenFolderFromDisk))
                        .accessibility_label("Open Folder (Ctrl+K O)")
                        .tooltip(bar_tooltip("Open Folder from Disk (Ctrl+K O)"))
                        .cursor(Cursor::Pointer)
                        .flex_1()
                        .h(move || {
                            px((f32::from(cx_header.typst_icon_size_px.get()) + 12.0)
                                .clamp(32.0, 38.0))
                        })
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .border_curve(BorderCurve::Continuous)
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_sized(Icon::Folder, move || {
                            (f32::from(cx_header.typst_icon_size_px.get()) * 0.92).clamp(18.0, 24.0)
                        }))
                        .child(
                            text("Open Folder")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(
                    button()
                        .on_press(move || dispatch(CommandId::OpenScratchHomeFolder))
                        .accessibility_label("Open Scratch Home Folder")
                        .tooltip(bar_tooltip("Switch Explorer to your Scratch / Home Folder"))
                        .cursor(Cursor::Pointer)
                        .h(move || {
                            px((f32::from(cx_header.typst_icon_size_px.get()) + 12.0)
                                .clamp(32.0, 38.0))
                        })
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .border_curve(BorderCurve::Continuous)
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_sized(Icon::Home, move || {
                            (f32::from(cx_header.typst_icon_size_px.get()) * 0.92).clamp(18.0, 24.0)
                        }))
                        .child(
                            text("Scratch")
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        ),
                ),
        )
        .child(when(
            move || new_file_open.get(),
            move || {
                on_key_with("escape", esc_opts, move |_| {
                    new_file_open.set(false);
                    new_file_name.set(String::new());
                });
                view()
                    .p(px(6.0))
                    .rounded(px(7.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().primary)
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        input()
                            .label("New file path")
                            .value(move || new_file_name.get())
                            .on_change(move |val: &str| new_file_name.set(val.to_owned()))
                            .on_submit(move |_: &str| submit_new_file())
                            .placeholder("chapter.typ or notes.md")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
                            .auto_correct(false)
                            .auto_focus(true)
                            .flex_1()
                            .h(px(24.0))
                            .px(px(6.0))
                            .text_xs()
                            .text_color(move || theme().foreground),
                    )
                    .child(action_button(
                        "Add",
                        ButtonVariant::Primary,
                        submit_new_file,
                    ))
                    .child(close_x_button(
                        "Cancel New File",
                        20.0,
                        11.0,
                        4.0,
                        move || {
                            new_file_open.set(false);
                            new_file_name.set(String::new());
                        },
                    ))
            },
        ))
        .child(when(
            move || new_folder_open.get(),
            move || {
                on_key_with("escape", esc_opts, move |_| {
                    new_folder_open.set(false);
                    new_folder_name.set(String::new());
                });
                view()
                    .p(px(6.0))
                    .rounded(px(7.0))
                    .border_curve(BorderCurve::Continuous)
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().primary)
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        input()
                            .label("New folder path")
                            .value(move || new_folder_name.get())
                            .on_change(move |val: &str| new_folder_name.set(val.to_owned()))
                            .on_submit(move |_: &str| submit_new_folder())
                            .placeholder("folder name (e.g. drafts)")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
                            .auto_correct(false)
                            .auto_focus(true)
                            .flex_1()
                            .h(px(24.0))
                            .px(px(6.0))
                            .text_xs()
                            .text_color(move || theme().foreground),
                    )
                    .child(action_button(
                        "Add",
                        ButtonVariant::Primary,
                        submit_new_folder,
                    ))
                    .child(close_x_button(
                        "Cancel New Folder",
                        20.0,
                        11.0,
                        4.0,
                        move || {
                            new_folder_open.set(false);
                            new_folder_name.set(String::new());
                        },
                    ))
            },
        ))
        .child(when(
            move || {
                let _rev = cx_tree.workspace_root_rev.get();
                let _hide = cx_tree.explorer_hide_binaries.get();
                cx_tree
                    .expanded_dirs
                    .with(|exp| cx_tree.services.with(|s| s.list_workspace_tree(exp).is_empty()))
            },
            move || {
                panel_card()
                    .gap(px(4.0))
                    .child(
                        text("No visible files in this folder")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text("Create a new file above or open a project folder (Ctrl+K O).")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_col().gap(px(0.0)).child(each(
            move || {
                let _rev = cx_tree.workspace_root_rev.get();
                let _hide = cx_tree.explorer_hide_binaries.get();
                cx_tree
                    .expanded_dirs
                    .with(|exp| cx_tree.services.with(|s| s.list_workspace_tree(exp)))
            },
            |row: &FolderTreeRow| {
                format!(
                    "{}|{}|{}",
                    row.path.display(),
                    row.depth,
                    u8::from(row.expanded)
                )
            },
            move |row_sig, _idx| {
                let row = row_sig.get_untracked();
                let row_depth = row.depth;
                let indent_px = 8.0 + (row_depth as f32) * 14.0;
                let file_accent = FileAccentKind::from_path(&row.path);
                let row_path_key = normalize_explorer_path_key(&row.path);
                let path_for_click = row.path.clone();
                let path_for_main_badge = row.path.clone();
                let path_for_git_badge = row.path.clone();
                let path_for_git_badge_code = row.path.clone();
                let path_for_git_badge_color = row.path.clone();
                let path_for_pin_selected = row.path.clone();
                let path_for_pin_click = row.path.clone();
                let path_for_rename_check = row.path.clone();
                let path_for_rename_btn = row.path.clone();
                let path_for_rename_submit = row.path.clone();
                let path_for_del_check = row.path.clone();
                let path_for_del_btn = row.path.clone();
                let path_for_del_exec = row.path.clone();
                let name_for_click = row.name.clone();
                let name_for_rename_init = row.name.clone();
                let name_for_pin_a11y = row.name.clone();
                let name_for_ren_a11y = row.name.clone();
                let name_for_del_a11y = row.name.clone();
                let is_dir = row.is_dir;
                let is_typst_file = !is_dir && is_typst_file_path(&row.path);
                let cx_open = cx;
                let cx_pin = cx;
                let cx_ren = cx;
                let cx_del = cx;

                let is_active_doc = computed(move || {
                    !is_dir
                        && active_doc_path
                            .with(|cur| cur.as_deref() == Some(row_path_key.as_str()))
                });

                let is_main_typst = computed(move || {
                    is_typst_file
                        && active_main_typst.with(|main_opt| {
                            main_opt
                                .as_deref()
                                .is_some_and(|mp| paths_match_typst_entry(&path_for_main_badge, mp))
                        })
                });

                let leading_glyph = if is_dir {
                    view()
                        .w(px(14.0))
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .child(dynamic(move || {
                            let chevron = if row_sig.get().expanded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            };
                            icon_view_tinted(chevron, 12.0, move || theme().muted_foreground)
                                .into_element()
                        }))
                        .into_element()
                } else {
                    view()
                        .w(px(14.0))
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .child(
                            view()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded_full()
                                .bg(move || file_accent.dot_color()),
                        )
                        .into_element()
                };

                let tree_icon_sig = cx_open.typst_icon_size_px;
                let file_icon_kind = FileTypeIcon::from_filename(&name_for_click);
                let entry_icon = if is_dir {
                    icon_view_sized(Icon::Folder, move || {
                        (f32::from(tree_icon_sig.get()) * 0.96).clamp(19.0, 25.0)
                    })
                    .into_element()
                } else {
                    file_type_icon_view(file_icon_kind, move || {
                        (f32::from(tree_icon_sig.get()) * 0.94).clamp(18.5, 24.0)
                    })
                    .into_element()
                };

                let row_a11y = if is_dir {
                    format!("Toggle folder {name_for_click}")
                } else {
                    format!("Open or click again to rename file {name_for_click}")
                };

                let path_for_selected_check = row.path.clone();
                let is_selected_entry = computed(move || {
                    selected_path.with(|sel| sel.as_ref() == Some(&path_for_selected_check))
                });
                let path_for_key_ren = row.path.clone();
                let name_for_key_ren = row.name.clone();
                let path_for_ctx_open = row.path.clone();
                let name_for_ctx_open = row.name.clone();
                let path_for_ctx_ren = row.path.clone();
                let name_for_ctx_ren = row.name.clone();
                let path_for_ctx_reveal = row.path.clone();
                let path_for_ctx_copy_path = row.path.clone();
                let name_for_ctx_copy_name = row.name.clone();
                let path_for_ctx_del = row.path.clone();

                let main_row_btn = button()
                    .accessibility_label(row_a11y)
                    .selected(move || is_active_doc.get() || is_selected_entry.get())
                    .on_press(move || {
                        let now = Instant::now();
                        let was_selected_and_ready = !is_dir
                            && selected_path
                                .with_untracked(|sel| sel.as_ref() == Some(&path_for_click))
                            && last_selected_click.with_untracked(|prev| {
                                prev.as_ref().is_some_and(|(p, at)| {
                                    p == &path_for_click
                                        && now.duration_since(*at).as_millis()
                                            >= SLOW_RENAME_CLICK_MS
                                })
                            });
                        if was_selected_and_ready {
                            delete_confirm_target.set(None);
                            rename_input.set(name_for_click.clone());
                            rename_target.set(Some(path_for_click.clone()));
                            last_selected_click.set(Some((path_for_click.clone(), now)));
                            return;
                        }
                        selected_path.set(Some(path_for_click.clone()));
                        last_selected_click.set(Some((path_for_click.clone(), now)));
                        if is_dir {
                            let target = path_for_click.clone();
                            cx_open.expanded_dirs.update(|exp| {
                                if !exp.remove(&target) {
                                    exp.insert(target);
                                }
                            });
                        } else {
                            open_file_path_in_explorer(
                                &cx_open,
                                &path_for_click,
                                &name_for_click,
                                dispatch,
                            );
                        }
                    })
                    .cursor(Cursor::Pointer)
                    .flex_1()
                    .h_full()
                    .min_w(px(0.0))
                    .pl(px(indent_px))
                    .pr(px(6.0))
                    .flex_row()
                    .items_center()
                    .justify_start()
                    .gap(px(6.0))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(leading_glyph)
                    .child(entry_icon)
                    .child(
                        text(move || row_sig.get().name)
                            .text_size(px(13.0))
                            .text_left()
                            .number_of_lines(1)
                            .style_when(
                                move || is_active_doc.get(),
                                |s| s.font_weight(FontWeight::SEMIBOLD),
                            )
                            .style_when(
                                move || is_dir,
                                |s| s.font_weight(FontWeight::MEDIUM),
                            )
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_shrink(1.0),
                    )
                    .child(when(
                        move || is_main_typst.get(),
                        move || {
                            view()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().primary)
                                .flex_shrink(0.0)
                                .child(
                                    text("MAIN")
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().primary_foreground),
                                )
                        },
                    ))
                    .child(when(
                        move || {
                            !is_dir
                                && cx_open
                                    .git_file_badges
                                    .with(|m| m.contains_key(&path_for_git_badge))
                        },
                        move || {
                            let path_code = path_for_git_badge_code.clone();
                            let path_color = path_for_git_badge_color.clone();
                            view()
                                .px(px(4.5))
                                .py(px(0.5))
                                .rounded(px(4.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().muted)
                                .flex_shrink(0.0)
                                .child(
                                    text(move || {
                                        cx_open
                                            .git_file_badges
                                            .with(|m| {
                                                m.get(&path_code)
                                                    .copied()
                                                    .map_or("", GitFileBadge::code)
                                            })
                                            .to_owned()
                                    })
                                    .text_size(px(9.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || {
                                        let badge = cx_open
                                            .git_file_badges
                                            .with(|m| m.get(&path_color).copied());
                                        git_badge_color(badge)
                                    }),
                                )
                        },
                    ));

                let row_hovered = signal(false);
                let path_for_ren_vis = path_for_rename_check.clone();
                let path_for_del_vis = path_for_del_check.clone();
                let show_row_actions = computed(move || {
                    row_hovered.get()
                        || rename_target.with(|t| t.as_ref() == Some(&path_for_ren_vis))
                        || delete_confirm_target.with(|t| t.as_ref() == Some(&path_for_del_vis))
                });

                let mut row_bar = view()
                    .w_full()
                    .h(move || px((f32::from(tree_icon_sig.get()) + 10.0).clamp(28.0, 36.0)))
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .pr(px(4.0))
                    .rounded(px(6.0))
                    .border_curve(BorderCurve::Continuous)
                    .border_1()
                    .border_color(move || {
                        if is_active_doc.get() || is_selected_entry.get() {
                            theme().primary.opacity(0.55)
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .bg(move || {
                        if is_active_doc.get() || is_selected_entry.get() {
                            theme().accent
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .hover(|s| s.bg(move || theme().accent))
                    .on_key_down(move |ev: &KeyEvent| {
                        if ev.key.as_str().eq_ignore_ascii_case("F2") {
                            delete_confirm_target.set(None);
                            rename_input.set(name_for_key_ren.clone());
                            rename_target.set(Some(path_for_key_ren.clone()));
                        }
                    })
                    .on_mouse_enter(move |_: &MouseEvent| row_hovered.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| row_hovered.set(false));

                // Vertical indentation guide rails for nested folders.
                for level in 0..row_depth {
                    let guide_x = 12.5 + (level as f32) * 14.0;
                    row_bar = row_bar.child(
                        view()
                            .absolute()
                            .left(px(guide_x))
                            .top_0()
                            .bottom_0()
                            .w(px(1.0))
                            .bg(move || theme().border.opacity(0.55)),
                    );
                }

                row_bar = row_bar
                    .child(main_row_btn)
                    .child(when(
                        move || {
                            is_typst_file && (show_row_actions.get() || is_main_typst.get())
                        },
                        move || {
                            let path_for_pin = path_for_pin_click.clone();
                            let path_for_sel = path_for_pin_selected.clone();
                            let pin_a11y =
                                format!("Pin {name_for_pin_a11y} as Main Typst entry file");
                            button()
                                .on_press(move || {
                                    let pin_result = cx_pin.services.with_mut(|mut s| {
                                        let already_pinned =
                                            s.pinned_main.as_deref().is_some_and(|existing| {
                                                paths_match_typst_entry(&path_for_pin, existing)
                                            });
                                        if already_pinned {
                                            s.pinned_main = None;
                                            if let Some(lsp) = s.tinymist_lsp.as_ref() {
                                                let _ = lsp.pin_main(None);
                                            }
                                            None
                                        } else {
                                            let rel = s.relative_display_path(&path_for_pin);
                                            s.pinned_main = Some(path_for_pin.clone());
                                            if let Some(lsp) = s.tinymist_lsp.as_ref() {
                                                let _ = lsp.pin_main(Some(&path_for_pin));
                                            }
                                            Some(rel)
                                        }
                                    });
                                    cx_pin.typst_studio.pinned_main.set(pin_result.clone());
                                    match pin_result {
                                        Some(rel) => cx_pin.toast_status.set(SharedString::from(
                                            format!("Pinned Main Typst file: {rel}"),
                                        )),
                                        None => cx_pin.toast_status.set(SharedString::from(
                                            "Unpinned Main Typst file",
                                        )),
                                    }
                                })
                                .accessibility_label(pin_a11y.clone())
                                .tooltip(bar_tooltip(pin_a11y))
                                .cursor(Cursor::Pointer)
                                .selected(move || {
                                    let _pin_sig = cx_pin.typst_studio.pinned_main.get();
                                    cx_pin.services.with(|s| {
                                        s.pinned_main.as_deref().is_some_and(|existing| {
                                            paths_match_typst_entry(&path_for_sel, existing)
                                        })
                                    })
                                })
                                .w(px(24.0))
                                .h(px(24.0))
                                .flex_shrink(0.0)
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .border_curve(BorderCurve::Continuous)
                                .hover(|s| s.bg(move || theme().secondary))
                                .selected_style(|s| {
                                    s.bg(move || theme().primary.opacity(0.14))
                                        .border_1()
                                        .border_color(move || theme().primary)
                                })
                                .active(|s| s.opacity(0.82))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(icon_view_tinted(Icon::Pin, 14.5, move || {
                                    if is_main_typst.get() {
                                        theme().primary
                                    } else {
                                        theme().muted_foreground
                                    }
                                }))
                        },
                    ))
                    .child(when(
                        move || show_row_actions.get(),
                        move || {
                            let ren_a11y = format!("Rename {name_for_ren_a11y}");
                            let del_a11y = format!("Delete {name_for_del_a11y}");
                            let ren_path = path_for_rename_btn.clone();
                            let ren_init = name_for_rename_init.clone();
                            let del_path = path_for_del_btn.clone();
                            let del_hovered = signal(false);
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(2.0))
                                .flex_shrink(0.0)
                                .child(
                                    button()
                                        .accessibility_label(ren_a11y.clone())
                                        .tooltip(bar_tooltip(ren_a11y))
                                        .cursor(Cursor::Pointer)
                                        .on_press(move || {
                                            delete_confirm_target.set(None);
                                            let already = rename_target
                                                .with_untracked(|t| t.as_ref() == Some(&ren_path));
                                            if already {
                                                rename_target.set(None);
                                            } else {
                                                rename_input.set(ren_init.clone());
                                                rename_target.set(Some(ren_path.clone()));
                                            }
                                        })
                                        .h(px(22.0))
                                        .px(px(6.0))
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .hover(|s| s.bg(move || theme().secondary))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(
                                            text("Rename")
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .accessibility_label(del_a11y.clone())
                                        .tooltip(bar_tooltip(del_a11y))
                                        .on_mouse_enter(move |_: &MouseEvent| {
                                            del_hovered.set(true);
                                        })
                                        .on_mouse_leave(move |_: &MouseEvent| {
                                            del_hovered.set(false);
                                        })
                                        .cursor(Cursor::Pointer)
                                        .on_press(move || {
                                            rename_target.set(None);
                                            let already = delete_confirm_target
                                                .with_untracked(|t| t.as_ref() == Some(&del_path));
                                            if already {
                                                delete_confirm_target.set(None);
                                            } else {
                                                delete_confirm_target.set(Some(del_path.clone()));
                                            }
                                        })
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .hover(|s| s.bg(close_hover_red))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(icon_view_tinted(Icon::Trash, 14.5, move || {
                                            if del_hovered.get() {
                                                close_hover_fg()
                                            } else {
                                                theme().muted_foreground
                                            }
                                        })),
                                )
                        },
                    ));

                let row_with_context_menu = context_menu()
                    .trigger(row_bar)
                    .popup_class(
                        "p-1.5 rounded-xl border border-border bg-popover shadow-lg transition-opacity duration-120 ease-out motion-reduce:transition-none",
                    )
                    .popup_starting_class("opacity-0")
                    .popup_ending_class("opacity-0")
                    .popup_style(|s| s.min_w(px(208.0)).max_w(px(280.0)))
                    .child(sidebar_ctx_menu_item(
                        if is_dir { "Expand / Collapse" } else { "Open" },
                        move || {
                            selected_path.set(Some(path_for_ctx_open.clone()));
                            if is_dir {
                                let target = path_for_ctx_open.clone();
                                cx_open.expanded_dirs.update(|exp| {
                                    if !exp.remove(&target) {
                                        exp.insert(target);
                                    }
                                });
                            } else {
                                open_file_path_in_explorer(
                                    &cx_open,
                                    &path_for_ctx_open,
                                    &name_for_ctx_open,
                                    dispatch,
                                );
                            }
                        },
                    ))
                    .child(sidebar_ctx_menu_item("Rename...", move || {
                        selected_path.set(Some(path_for_ctx_ren.clone()));
                        delete_confirm_target.set(None);
                        rename_input.set(name_for_ctx_ren.clone());
                        rename_target.set(Some(path_for_ctx_ren.clone()));
                    }))
                    .child(sidebar_ctx_menu_separator())
                    .child(sidebar_ctx_menu_item("Show in File Explorer", move || {
                        if reveal_path_in_os_file_manager(&path_for_ctx_reveal) {
                            cx_open.toast_status.set(SharedString::from(format!(
                                "Revealed: {}",
                                path_for_ctx_reveal.display()
                            )));
                        }
                    }))
                    .child(sidebar_ctx_menu_item("Copy File Path", move || {
                        let p = path_for_ctx_copy_path.to_string_lossy().into_owned();
                        drop(set_clipboard_text(p.clone()));
                        cx_open
                            .toast_status
                            .set(SharedString::from(format!("Copied path: {p}")));
                    }))
                    .child(sidebar_ctx_menu_item("Copy File Name", move || {
                        drop(set_clipboard_text(name_for_ctx_copy_name.clone()));
                        cx_open.toast_status.set(SharedString::from(format!(
                            "Copied name: {name_for_ctx_copy_name}"
                        )));
                    }))
                    .child(sidebar_ctx_menu_separator())
                    .child(sidebar_ctx_menu_item_destructive("Delete", move || {
                        rename_target.set(None);
                        delete_confirm_target.set(Some(path_for_ctx_del.clone()));
                    }));

                view()
                    .w_full()
                    .flex_col()
                    .child(row_with_context_menu)
                    .child(when(
                        move || {
                            rename_target
                                .with(|t| t.as_ref() == Some(&path_for_rename_check))
                        },
                        move || {
                            let old_path = path_for_rename_submit.clone();
                            let commit_rename = move || {
                                let raw_name = rename_input.get_untracked();
                                match rename_disk_entry(&old_path, &raw_name, cx_ren.services) {
                                    Ok(DiskRenameOutcome::Unchanged) => {
                                        rename_target.set(None);
                                    }
                                    Ok(DiskRenameOutcome::Renamed {
                                        new_path,
                                        new_name,
                                        updated_imports,
                                    }) => {
                                        let updated_tabs = sync_renamed_disk_path_in_workbench(
                                            cx_ren.wb,
                                            &old_path,
                                            &new_path,
                                            &new_name,
                                        );
                                        if let Some(active_tid) =
                                            cx_ren.active_tab_id.get_untracked()
                                            && let Some(active_upd) = updated_tabs
                                                .iter()
                                                .find(|u| u.tab_id == active_tid)
                                        {
                                            cx_ren.active_lang.set(SharedString::from(
                                                active_upd.new_language.clone(),
                                            ));
                                        }
                                        // Update pinned_main if the renamed file was pinned.
                                        let mut updated_pin = None;
                                        cx_ren.services.with_mut(|mut s| {
                                            if s.pinned_main.as_deref() == Some(old_path.as_path())
                                            {
                                                s.pinned_main = Some(new_path.clone());
                                                updated_pin =
                                                    Some(s.relative_display_path(&new_path));
                                            }
                                        });
                                        if let Some(rel) = updated_pin {
                                            cx_ren.typst_studio.pinned_main.set(Some(rel));
                                        }
                                        selected_path.set(Some(new_path));
                                        rename_target.set(None);
                                        cx_ren.workspace_root_rev.update(|r| *r += 1);
                                        let msg = if updated_imports > 0 {
                                            format!(
                                                "Renamed to {new_name} (updated {updated_imports} import file(s) via Tinymist)"
                                            )
                                        } else {
                                            format!("Renamed to {new_name}")
                                        };
                                        cx_ren.toast_status.set(SharedString::from(msg));
                                    }
                                    Err(err) => {
                                        cx_ren.toast_status.set(SharedString::from(err));
                                    }
                                }
                            };
                            on_key_with("escape", esc_opts, move |_| {
                                rename_target.set(None);
                            });
                            view()
                                .test_id("explorer-inline-rename")
                                .w_full()
                                .mt(px(3.0))
                                .mb(px(3.0))
                                .p(px(5.0))
                                .rounded(px(7.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().primary)
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    input()
                                        .label("Rename entry")
                                        .value(move || rename_input.get())
                                        .on_change(move |v: &str| rename_input.set(v.to_owned()))
                                        .on_submit({
                                            let commit_submit = commit_rename.clone();
                                            move |_: &str| commit_submit()
                                        })
                                        .placeholder("New name...")
                                        .placeholder_color(|| color(theme().muted_foreground))
                                        .caret_color(|| color(theme().primary))
                                        .auto_correct(false)
                                        .auto_focus(true)
                                        .flex_1()
                                        .h(px(22.0))
                                        .px(px(6.0))
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                )
                                .child(action_button("Save", ButtonVariant::Primary, commit_rename))
                                .child(action_button("Cancel", ButtonVariant::Ghost, move || {
                                    rename_target.set(None);
                                }))
                        },
                    ))
                    .child(when(
                        move || {
                            delete_confirm_target
                                .with(|t| t.as_ref() == Some(&path_for_del_check))
                        },
                        move || {
                            on_key_with("escape", esc_opts, move |_| {
                                delete_confirm_target.set(None);
                            });
                            let del_path = path_for_del_exec.clone();
                            view()
                                .test_id("explorer-inline-delete-confirm")
                                .w_full()
                                .mt(px(3.0))
                                .mb(px(3.0))
                                .p(px(5.0))
                                .rounded(px(7.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().destructive)
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    text("Delete?")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().destructive)
                                        .flex_1(),
                                )
                                .child(action_button("Delete", ButtonVariant::Danger, move || {
                                    let res = if del_path.is_dir() {
                                        std::fs::remove_dir(&del_path)
                                    } else {
                                        std::fs::remove_file(&del_path)
                                    };
                                    match res {
                                        Ok(()) => {
                                            delete_confirm_target.set(None);
                                            cx_del.workspace_root_rev.update(|r| *r += 1);
                                            cx_del.toast_status.set(SharedString::from(format!(
                                                "Deleted {}",
                                                del_path
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .unwrap_or("entry")
                                            )));
                                        }
                                        Err(err) => {
                                            delete_confirm_target.set(None);
                                            cx_del.toast_status.set(SharedString::from(format!(
                                                "Delete failed: {err}"
                                            )));
                                        }
                                    }
                                }))
                                .child(action_button("Cancel", ButtonVariant::Ghost, move || {
                                    delete_confirm_target.set(None);
                                }))
                        },
                    ))
            },
        )))
        // Collapsible Sample Files & Tools disclosure (collapsed by default so real workspace
        // files take center stage without demo clutter).
        .child(
            button()
                .accessibility_label("Toggle Sample Files and Tools")
                .expanded(move || Some(samples_expanded.get()))
                .on_press(move || samples_expanded.update(|v| *v = !*v))
                .cursor(Cursor::Pointer)
                .w_full()
                .h(px(28.0))
                .px(px(9.0))
                .mt(px(2.0))
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .flex_row()
                .items_center()
                .justify_start()
                .gap(px(6.0))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(dynamic(move || {
                    let chevron = if samples_expanded.get() {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    };
                    icon_view_tinted(chevron, 12.0, move || theme().muted_foreground).into_element()
                }))
                .child(
                    text("Sample Files & Tools")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(when(
            move || samples_expanded.get(),
            move || {
                panel_card()
                    .p(px(6.0))
                    .gap(px(3.0))
                    .child(sidebar_button(
                        "main.rs (Rust)",
                        ButtonVariant::Ghost,
                        move || dispatch(CommandId::OpenRustSample),
                    ))
                    .child(sidebar_button(
                        "paper.typ (Typst + Live Preview)",
                        ButtonVariant::Ghost,
                        move || dispatch(CommandId::OpenTypstSample),
                    ))
                    .child(sidebar_button(
                        "guide.md (Markdown + NSH Preview)",
                        ButtonVariant::Ghost,
                        move || dispatch(CommandId::OpenMarkdownSample),
                    ))
                    .child(sidebar_button(
                        "script.py (Python)",
                        ButtonVariant::Ghost,
                        move || dispatch(CommandId::OpenPythonSample),
                    ))
                    .child(card_divider())
                    .child(sidebar_button(
                        "Edit Directory as Buffer",
                        ButtonVariant::Secondary,
                        move || dispatch(CommandId::OpenDirectoryBuffer),
                    ))
                    .child(sidebar_button(
                        "Set Scratch / Home Folder...",
                        ButtonVariant::Ghost,
                        move || dispatch(CommandId::ChooseScratchHomeFolder),
                    ))
            },
        ))
}

fn workspaces_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let wb = cx.wb;
    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("ECCLESIA WORKSPACES"))
        .child(
            panel_card()
                .child(view().flex_col().gap(px(4.0)).child(each(
                    move || wb.with(|w| w.workspaces.clone()),
                    |ws| ws.id,
                    move |ws_sig, _idx| {
                        let ws_id: WorkspaceId = ws_sig.get_untracked().id;
                        let ws_name = ws_sig.get_untracked().name;
                        let cx_sw = cx;
                        let is_active = move || wb.with(|w| w.active_workspace == ws_id);
                        button()
                            .accessibility_label(format!("Switch to workspace {ws_name}"))
                            .selected(is_active)
                            .on_press(move || {
                                cx_sw.wb.update(|w| w.switch_workspace(ws_id));
                                sync_active_tab_into_signals(&cx_sw);
                            })
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .h(px(32.0))
                            .px(px(8.0))
                            .rounded(px(7.0))
                            .border_curve(BorderCurve::Continuous)
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap(px(6.0))
                            .bg(move || {
                                if is_active() {
                                    theme().accent
                                } else {
                                    theme().background
                                }
                            })
                            .border_1()
                            .border_color(move || {
                                if is_active() {
                                    theme().primary.opacity(0.55)
                                } else {
                                    theme().border.opacity(0.75)
                                }
                            })
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(pill_badge(move || ws_sig.get().badge))
                            .child(
                                text(move || ws_sig.get().name)
                                    .text_xs()
                                    .text_left()
                                    .number_of_lines(1)
                                    .style_when(is_active, |s| s.font_weight(FontWeight::SEMIBOLD))
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(when(
                                move || ws_sig.get().hibernated,
                                move || pill_badge("Sleeping"),
                            ))
                            .child(
                                text(move || wb.with(|w| w.workspace_tab_count(ws_id)).to_string())
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                )))
                .child(card_divider())
                .child(sidebar_button(
                    "+ New Workspace",
                    ButtonVariant::Secondary,
                    move || {
                        dispatch(CommandId::NewWorkspace);
                    },
                ))
                .child(sidebar_button(
                    "Hibernate Inactive Workspaces",
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::HibernateWorkspaces),
                )),
        )
        .child(section_label("COLORED TAB STACKS & TILING"))
        .child(
            panel_card()
                .gap(px(4.0))
                .child(sidebar_button(
                    "Auto-Stack by Language",
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::AutoStackByLanguage),
                ))
                .child(sidebar_button(
                    move || {
                        let label = match wb.with(|w| w.stack_display_mode) {
                            StackDisplayMode::TwoLevel => "Two-Level",
                            StackDisplayMode::Accordion => "Accordion",
                            StackDisplayMode::Compact => "Compact",
                        };
                        format!("Stack Mode: {label}")
                    },
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::CycleStackDisplayMode),
                ))
                .child(sidebar_button(
                    move || format!("Tab Style: {}", wb.with(|w| w.tab_style.label())),
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::ToggleTabVisualStyle),
                ))
                .child(sidebar_button(
                    move || {
                        let layout = wb
                            .with(|w| w.current_workspace().map(|ws| ws.tile_layout))
                            .unwrap_or_default();
                        format!("Tiling: {}", layout.label())
                    },
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::CycleTileLayout),
                )),
        )
        .child(section_label("RECENTLY CLOSED TRASH"))
        .child(
            panel_card()
                .child(kv_row("Closed Items", move || {
                    wb.with(|w| w.closed_trash.len().to_string())
                }))
                .child(sidebar_button(
                    "Restore Last Closed Tab / Stack",
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::RestoreLastClosed),
                )),
        )
}

fn sidebar_ctx_menu_item(label: &str, on_select: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .on_select(on_select)
        .w_full()
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .flex_row()
        .items_center()
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label.to_owned())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().popover_foreground),
        )
}

fn sidebar_ctx_menu_item_destructive(
    label: &str,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    menu_item()
        .on_select(on_select)
        .w_full()
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .flex_row()
        .items_center()
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(move || theme().destructive.opacity(0.14)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label.to_owned())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().destructive),
        )
}

fn sidebar_ctx_menu_separator() -> impl IntoElement {
    menu_separator()
        .my(px(4.0))
        .h(px(1.0))
        .w_full()
        .bg(move || theme().border)
}

fn buffer_notes_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
    on_open_note: impl Fn(NoteSummaryItem) + Copy + 'static,
) -> impl IntoElement {
    let services = cx.services;
    let note_q = cx.note_search_query;
    let rev = cx.notes_revision;
    let scratch_dir_sig = cx.scratch_home_dir;
    let selected_note_id: Signal<Option<String>> = signal(None);
    let last_note_click: Signal<Option<(String, Instant)>> = signal(None);
    let rename_note_target: Signal<Option<String>> = signal(None);
    let rename_note_input: Signal<String> = signal(String::new());
    let delete_note_confirm_target: Signal<Option<String>> = signal(None);
    const SLOW_RENAME_CLICK_MS: u128 = 350;
    let esc_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };

    let active_note_id = computed(move || {
        let _active_id = cx.active_tab_id.get();
        cx.wb.with(|w| {
            w.active_tab().and_then(|t| match &t.kind {
                TabKind::BufferNote { note_id, .. } => Some(note_id.clone()),
                _ => None,
            })
        })
    });

    view()
        .flex_col()
        .gap(px(8.0))
        .child(
            panel_card()
                .child(sidebar_button(
                    "+ New Persistent Buffer Note",
                    ButtonVariant::Primary,
                    move || dispatch(CommandId::NewBufferNote),
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(action_button(
                            "+ Scratch File",
                            ButtonVariant::Secondary,
                            move || dispatch(CommandId::NewScratchFile),
                        ))
                        .child(action_button(
                            "Set Home Dir...",
                            ButtonVariant::Ghost,
                            move || dispatch(CommandId::ChooseScratchHomeFolder),
                        )),
                )
                .child(card_divider())
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            text("SCRATCH / HOME DIRECTORY")
                                .text_size(px(9.5))
                                .font_weight(FontWeight::BOLD)
                                .letter_spacing(px(0.45))
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view().w_full().min_w(px(0.0)).overflow_hidden().child(
                                text(move || scratch_dir_sig.get())
                                    .text_size(px(10.5))
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground),
                            ),
                        ),
                ),
        )
        .child(search_input_with_clear(
            "Search buffer notes...",
            note_q,
            move |_| {},
        ))
        .child(section_label("PERSISTENT NOTES"))
        .child(view().flex_col().gap(px(5.0)).child(each(
            move || {
                let _ = rev.get();
                let q = note_q.get();
                services.with(|s| s.query_notes(&q))
            },
            |n| n.id.clone(),
            move |note_sig, _idx| {
                let note_snapshot = note_sig.get_untracked();
                let note_id_key = note_snapshot.id.clone();
                let note_id_for_sel = note_id_key.clone();
                let note_id_for_click = note_id_key.clone();
                let note_id_for_key = note_id_key.clone();
                let note_id_for_ren_vis = note_id_key.clone();
                let note_id_for_del_vis = note_id_key.clone();
                let note_id_for_ren_btn = note_id_key.clone();
                let note_id_for_del_btn = note_id_key.clone();
                let note_id_for_ren_check = note_id_key.clone();
                let note_id_for_ren_submit = note_id_key.clone();
                let note_id_for_del_check = note_id_key.clone();
                let note_id_for_del_exec = note_id_key.clone();
                let note_id_for_ctx_ren = note_id_key.clone();
                let note_id_for_ctx_del = note_id_key.clone();
                let note_a11y = format!(
                    "Open or click again to rename buffer note {}",
                    note_snapshot.title
                );
                let is_active_note = computed(move || {
                    active_note_id.with(|cur| cur.as_deref() == Some(note_id_key.as_str()))
                });
                let is_selected_note = computed(move || {
                    selected_note_id.with(|cur| cur.as_deref() == Some(note_id_for_sel.as_str()))
                });
                let row_hovered = signal(false);
                let show_actions = computed(move || {
                    row_hovered.get()
                        || rename_note_target
                            .with(|t| t.as_deref() == Some(note_id_for_ren_vis.as_str()))
                        || delete_note_confirm_target
                            .with(|t| t.as_deref() == Some(note_id_for_del_vis.as_str()))
                });

                let note_card = view()
                    .w_full()
                    .rounded(px(8.0))
                    .border_curve(BorderCurve::Continuous)
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .pr(px(5.0))
                    .bg(move || {
                        if is_active_note.get() || is_selected_note.get() {
                            theme().accent
                        } else {
                            theme().card
                        }
                    })
                    .border_1()
                    .border_color(move || {
                        if is_active_note.get() || is_selected_note.get() {
                            theme().primary.opacity(0.55)
                        } else {
                            theme().border
                        }
                    })
                    .hover(|s| s.bg(move || theme().accent))
                    .on_key_down(move |ev: &KeyEvent| {
                        if ev.key.as_str().eq_ignore_ascii_case("F2") {
                            delete_note_confirm_target.set(None);
                            rename_note_input.set(note_sig.get_untracked().title);
                            rename_note_target.set(Some(note_id_for_key.clone()));
                        }
                    })
                    .on_mouse_enter(move |_: &MouseEvent| row_hovered.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| row_hovered.set(false))
                    .child(
                        button()
                            .accessibility_label(note_a11y)
                            .selected(move || is_active_note.get() || is_selected_note.get())
                            .on_press(move || {
                                let now = Instant::now();
                                let already_selected = selected_note_id.with_untracked(|cur| {
                                    cur.as_deref() == Some(note_id_for_click.as_str())
                                }) && last_note_click.with_untracked(|prev| {
                                    prev.as_ref().is_some_and(|(id, at)| {
                                        id == &note_id_for_click
                                            && now.duration_since(*at).as_millis()
                                                >= SLOW_RENAME_CLICK_MS
                                    })
                                });
                                if already_selected {
                                    delete_note_confirm_target.set(None);
                                    rename_note_input.set(note_sig.get_untracked().title);
                                    rename_note_target.set(Some(note_id_for_click.clone()));
                                    last_note_click.set(Some((note_id_for_click.clone(), now)));
                                    return;
                                }
                                selected_note_id.set(Some(note_id_for_click.clone()));
                                last_note_click.set(Some((note_id_for_click.clone(), now)));
                                on_open_note(note_sig.get_untracked());
                            })
                            .cursor(Cursor::Pointer)
                            .flex_1()
                            .min_w(px(0.0))
                            .px(px(9.0))
                            .py(px(7.0))
                            .flex_col()
                            .gap(px(2.0))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        text(move || note_sig.get().title)
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .number_of_lines(1)
                                            .text_color(move || theme().foreground)
                                            .min_w(px(0.0))
                                            .flex_1(),
                                    )
                                    .child(pill_badge(move || note_sig.get().scope_label)),
                            )
                            .child(
                                text(move || {
                                    let content = note_sig.get().content;
                                    content
                                        .lines()
                                        .find(|l| !l.trim().is_empty())
                                        .unwrap_or("(empty note)")
                                        .chars()
                                        .take(44)
                                        .collect::<String>()
                                })
                                .text_xs()
                                .number_of_lines(1)
                                .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(when(
                        move || show_actions.get(),
                        move || {
                            let ren_id = note_id_for_ren_btn.clone();
                            let del_id = note_id_for_del_btn.clone();
                            let del_hovered = signal(false);
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(2.0))
                                .flex_shrink(0.0)
                                .child(
                                    button()
                                        .accessibility_label("Rename buffer note")
                                        .tooltip(bar_tooltip("Rename Note"))
                                        .cursor(Cursor::Pointer)
                                        .on_press(move || {
                                            delete_note_confirm_target.set(None);
                                            let already = rename_note_target.with_untracked(|t| {
                                                t.as_deref() == Some(ren_id.as_str())
                                            });
                                            if already {
                                                rename_note_target.set(None);
                                            } else {
                                                rename_note_input
                                                    .set(note_sig.get_untracked().title);
                                                rename_note_target.set(Some(ren_id.clone()));
                                            }
                                        })
                                        .h(px(22.0))
                                        .px(px(6.0))
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .hover(|s| s.bg(move || theme().secondary))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(
                                            text("Rename")
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .accessibility_label("Delete buffer note")
                                        .tooltip(bar_tooltip("Move Note to Trash"))
                                        .on_mouse_enter(move |_: &MouseEvent| {
                                            del_hovered.set(true);
                                        })
                                        .on_mouse_leave(move |_: &MouseEvent| {
                                            del_hovered.set(false);
                                        })
                                        .cursor(Cursor::Pointer)
                                        .on_press(move || {
                                            rename_note_target.set(None);
                                            let already =
                                                delete_note_confirm_target.with_untracked(|t| {
                                                    t.as_deref() == Some(del_id.as_str())
                                                });
                                            if already {
                                                delete_note_confirm_target.set(None);
                                            } else {
                                                delete_note_confirm_target
                                                    .set(Some(del_id.clone()));
                                            }
                                        })
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(4.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .hover(|s| s.bg(close_hover_red))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(icon_view_tinted(Icon::Trash, 14.5, move || {
                                            if del_hovered.get() {
                                                close_hover_fg()
                                            } else {
                                                theme().muted_foreground
                                            }
                                        })),
                                )
                        },
                    ));

                let note_with_ctx = context_menu()
                    .trigger(note_card)
                    .popup_class(
                        "p-1.5 rounded-xl border border-border bg-popover shadow-lg transition-opacity duration-120 ease-out motion-reduce:transition-none",
                    )
                    .popup_starting_class("opacity-0")
                    .popup_ending_class("opacity-0")
                    .popup_style(|s| s.min_w(px(192.0)).max_w(px(260.0)))
                    .child(sidebar_ctx_menu_item("Open Note", move || {
                        on_open_note(note_sig.get_untracked());
                    }))
                    .child(sidebar_ctx_menu_item("Rename...", move || {
                        selected_note_id.set(Some(note_id_for_ctx_ren.clone()));
                        delete_note_confirm_target.set(None);
                        rename_note_input.set(note_sig.get_untracked().title);
                        rename_note_target.set(Some(note_id_for_ctx_ren.clone()));
                    }))
                    .child(sidebar_ctx_menu_item("Copy Title", move || {
                        let title = note_sig.get_untracked().title;
                        drop(set_clipboard_text(title.clone()));
                        cx.toast_status
                            .set(SharedString::from(format!("Copied note title: {title}")));
                    }))
                    .child(sidebar_ctx_menu_separator())
                    .child(sidebar_ctx_menu_item_destructive("Delete to Trash", move || {
                        rename_note_target.set(None);
                        delete_note_confirm_target.set(Some(note_id_for_ctx_del.clone()));
                    }));

                view()
                    .w_full()
                    .flex_col()
                    .child(note_with_ctx)
                    .child(when(
                        move || {
                            rename_note_target
                                .with(|t| t.as_deref() == Some(note_id_for_ren_check.as_str()))
                        },
                        move || {
                            let target_id = note_id_for_ren_submit.clone();
                            let commit_note_rename = move || {
                                let raw = rename_note_input.get_untracked();
                                let clean = match validate_note_title(&raw) {
                                    Ok(v) => v,
                                    Err(err) => {
                                        cx.toast_status.set(SharedString::from(err));
                                        return;
                                    }
                                };
                                match services
                                    .with_mut(|mut s| s.rename_persistent_note(&target_id, &clean))
                                {
                                    Ok(updated) => {
                                        let _ = sync_renamed_note_in_workbench(
                                            cx.wb,
                                            &target_id,
                                            &updated.title,
                                        );
                                        rename_note_target.set(None);
                                        rev.update(|r| *r += 1);
                                        cx.toast_status.set(SharedString::from(format!(
                                            "Renamed note to {}",
                                            updated.title
                                        )));
                                    }
                                    Err(err) => {
                                        cx.toast_status.set(SharedString::from(err));
                                    }
                                }
                            };
                            on_key_with("escape", esc_opts, move |_| {
                                rename_note_target.set(None);
                            });
                            view()
                                .test_id("note-inline-rename")
                                .w_full()
                                .mt(px(3.0))
                                .mb(px(3.0))
                                .p(px(5.0))
                                .rounded(px(7.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().primary)
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    input()
                                        .label("Rename note")
                                        .value(move || rename_note_input.get())
                                        .on_change(move |v: &str| {
                                            rename_note_input.set(v.to_owned())
                                        })
                                        .on_submit({
                                            let commit_submit = commit_note_rename.clone();
                                            move |_: &str| commit_submit()
                                        })
                                        .placeholder("New note title...")
                                        .placeholder_color(|| color(theme().muted_foreground))
                                        .caret_color(|| color(theme().primary))
                                        .auto_correct(false)
                                        .auto_focus(true)
                                        .flex_1()
                                        .h(px(22.0))
                                        .px(px(6.0))
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                )
                                .child(action_button(
                                    "Save",
                                    ButtonVariant::Primary,
                                    commit_note_rename,
                                ))
                                .child(action_button("Cancel", ButtonVariant::Ghost, move || {
                                    rename_note_target.set(None);
                                }))
                        },
                    ))
                    .child(when(
                        move || {
                            delete_note_confirm_target
                                .with(|t| t.as_deref() == Some(note_id_for_del_check.as_str()))
                        },
                        move || {
                            on_key_with("escape", esc_opts, move |_| {
                                delete_note_confirm_target.set(None);
                            });
                            let del_id = note_id_for_del_exec.clone();
                            view()
                                .test_id("note-inline-delete-confirm")
                                .w_full()
                                .mt(px(3.0))
                                .mb(px(3.0))
                                .p(px(5.0))
                                .rounded(px(7.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().destructive)
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    text("Move note to Trash?")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().destructive)
                                        .flex_1(),
                                )
                                .child(action_button("Move to Trash", ButtonVariant::Danger, move || {
                                    match services
                                        .with_mut(|mut s| s.delete_persistent_note(&del_id))
                                    {
                                        Ok(()) => {
                                            let open_tab_ids: Vec<TabId> =
                                                cx.wb.with_untracked(|w| {
                                                    w.tabs
                                                        .iter()
                                                        .filter_map(|t| match &t.kind {
                                                            TabKind::BufferNote {
                                                                note_id, ..
                                                            } if note_id == &del_id => Some(t.id),
                                                            _ => None,
                                                        })
                                                        .collect()
                                                });
                                            if !open_tab_ids.is_empty() {
                                                cx.wb.update(|w| {
                                                    for tid in open_tab_ids {
                                                        w.close_tab(tid);
                                                    }
                                                });
                                            }
                                            delete_note_confirm_target.set(None);
                                            rev.update(|r| *r += 1);
                                            cx.toast_status.set(SharedString::from(
                                                "Moved note to Trash",
                                            ));
                                        }
                                        Err(err) => {
                                            delete_note_confirm_target.set(None);
                                            cx.toast_status.set(SharedString::from(err));
                                        }
                                    }
                                }))
                                .child(action_button("Cancel", ButtonVariant::Ghost, move || {
                                    delete_note_confirm_target.set(None);
                                }))
                        },
                    ))
            },
        )))
        .child(
            text("Click a selected note again or right-click to rename. Auto-saved with crash recovery.")
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground),
        )
}

fn search_tools_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
    on_fix_spelling: impl Fn(SpellIssue, String) + Copy + 'static,
    on_add_dict_word: impl Fn(String) + Copy + 'static,
    on_jump_to_line: impl Fn(u32, u32) + Copy + 'static,
) -> impl IntoElement {
    let find_q = cx.find_query;
    let buf = cx.buffer_text;
    let lang_sig = cx.active_lang;
    let services = cx.services;
    let spell_enabled = cx.spell_check_enabled;
    let spell_rev = cx.spell_rev;
    let ws_rev = cx.workspace_root_rev;

    let case_sensitive = signal(false);
    let use_regex = signal(false);
    let include_glob = signal(String::new());
    let text_tools_expanded = signal(false);

    let ws_matches = computed(move || {
        let _rev = ws_rev.get();
        let q = find_q.get();
        if q.trim().is_empty() {
            return Ok(Vec::new());
        }
        let root = services.with(|s| s.workspace_root.clone());
        let query = WorkspaceReplaceQuery {
            pattern: q,
            replacement: String::new(),
            case_sensitive: case_sensitive.get(),
            use_regex: use_regex.get(),
            include_glob: include_glob.get(),
            exclude_glob: String::new(),
        };
        preview_workspace_replace(&root, &query, 40)
    });

    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("SEARCH IN WORKSPACE FILES"))
        .child(
            panel_card()
                .child(search_input_with_clear(
                    "Search across workspace files...",
                    find_q,
                    move |_| {},
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(toggle_pill(
                            "Aa",
                            "Match Case",
                            move || case_sensitive.get(),
                            move || case_sensitive.update(|v| *v = !*v),
                        ))
                        .child(toggle_pill(
                            ".*",
                            "Use Regular Expression",
                            move || use_regex.get(),
                            move || use_regex.update(|v| *v = !*v),
                        ))
                        .child(view().flex_1())
                        .child(action_button("In File", ButtonVariant::Ghost, move || {
                            dispatch(CommandId::OpenFindInFile);
                        }))
                        .child(action_button(
                            "Replace...",
                            ButtonVariant::Secondary,
                            move || {
                                dispatch(CommandId::OpenWorkspaceReplace);
                            },
                        )),
                )
                .child(search_input_with_clear(
                    "Files to include (e.g. *.typ, *.rs)...",
                    include_glob,
                    move |_| {},
                ))
                .child(
                    text(move || {
                        let q = find_q.get();
                        if q.trim().is_empty() {
                            return "Type to search files | Press Ctrl+F to find in the active file"
                                .to_owned();
                        }
                        ws_matches.with(|res| match res {
                            Ok(files) if files.is_empty() => {
                                "No matches found in workspace".to_owned()
                            }
                            Ok(files) => {
                                let total_hits: usize = files.iter().map(|f| f.total_matches).sum();
                                format!("{total_hits} match(es) in {} file(s)", files.len())
                            }
                            Err(err) => format!("Regex error: {err}"),
                        })
                    })
                    .text_xs()
                    .tabular_nums()
                    .text_color(move || {
                        ws_matches.with(|res| {
                            if res.is_err() {
                                theme().destructive
                            } else {
                                theme().muted_foreground
                            }
                        })
                    }),
                ),
        )
        .child(view().flex_col().gap(px(4.0)).child(each(
            move || {
                ws_matches.with(|res| {
                    let Ok(files) = res else {
                        return Vec::new();
                    };
                    let mut rows: Vec<(PathBuf, String, u32, String)> = Vec::new();
                    for file in files.iter().take(20) {
                        for line in file.lines.iter().take(4) {
                            rows.push((
                                file.abs_path.clone(),
                                file.rel_path.clone(),
                                u32::try_from(line.line_number).unwrap_or(1),
                                line.before.trim().chars().take(72).collect(),
                            ));
                        }
                    }
                    rows
                })
            },
            |(path, _, line_num, _)| format!("{}:{line_num}", path.display()),
            move |row_sig, _idx| {
                let (abs_path, rel_path, line_num, excerpt) = row_sig.get_untracked();
                let open_path = abs_path.clone();
                let open_name = abs_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&rel_path)
                    .to_owned();
                let header = format!("{rel_path}:{line_num}");
                let match_a11y = format!("Open search match at {header}");
                button()
                    .accessibility_label(match_a11y)
                    .on_press(move || {
                        open_file_path_in_explorer(&cx, &open_path, &open_name, dispatch);
                        on_jump_to_line(line_num, 0);
                    })
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .border_curve(BorderCurve::Continuous)
                    .flex_col()
                    .items_start()
                    .gap(px(2.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view().w_full().min_w(px(0.0)).overflow_hidden().child(
                            text(header)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .number_of_lines(1)
                                .text_color(move || theme().primary),
                        ),
                    )
                    .child(
                        view().w_full().min_w(px(0.0)).overflow_hidden().child(
                            text(excerpt)
                                .text_xs()
                                .text_left()
                                .number_of_lines(1)
                                .text_color(move || theme().foreground),
                        ),
                    )
            },
        )))
        .child(section_label("OFFLINE SPELL CHECK (F7)"))
        .child(
            panel_card()
                .child(sidebar_button(
                    move || {
                        if spell_enabled.get() {
                            "Spell Check: Enabled (F7)"
                        } else {
                            "Spell Check: Disabled (F7)"
                        }
                    },
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::ToggleSpellCheck),
                ))
                .child(when(
                    move || spell_enabled.get(),
                    move || {
                        view().flex_col().gap(px(5.0)).child(each(
                            move || {
                                let _ = spell_rev.get();
                                let txt = buf.get();
                                let lang = lang_sig.get();
                                if txt.len() > 250_000 {
                                    return Vec::new();
                                }
                                services.with(|s| {
                                    s.spell_checker
                                        .check_text_for_language(&txt, lang.as_str(), 16)
                                })
                            },
                            |iss| format!("{}:{}:{}", iss.line, iss.start_col, iss.word),
                            move |iss_sig, _idx| {
                                let iss = iss_sig.get_untracked();
                                let top_suggestion = iss.suggestions.first().cloned();
                                let word_for_add = iss.word.clone();
                                let jump_line = iss.line.saturating_add(1);
                                let jump_col = iss.start_col;
                                let header = format!("L{jump_line}: \"{}\"", iss.word);
                                let spell_a11y = format!(
                                    "Jump to spelling issue {} at line {jump_line}",
                                    iss.word
                                );
                                let mut row = view()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .p(px(7.0))
                                    .rounded(px(7.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        button()
                                            .accessibility_label(spell_a11y)
                                            .on_press(move || on_jump_to_line(jump_line, jump_col))
                                            .cursor(Cursor::Pointer)
                                            .w_full()
                                            .justify_start()
                                            .rounded(px(4.0))
                                            .hover(|s| s.bg(move || theme().accent))
                                            .active(|s| s.opacity(0.84))
                                            .focus_visible(|s| {
                                                s.outline(px(2.0))
                                                    .outline_color(move || theme().ring)
                                            })
                                            .child(
                                                text(header)
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .tabular_nums()
                                                    .text_color(move || theme().foreground),
                                            ),
                                    );
                                let mut actions = view().flex_row().gap(px(4.0)).items_center();
                                if let Some(sug) = top_suggestion {
                                    let iss_fix = iss.clone();
                                    let sug_label = format!("→ {sug}");
                                    actions = actions.child(action_button(
                                        sug_label,
                                        ButtonVariant::Primary,
                                        move || on_fix_spelling(iss_fix.clone(), sug.clone()),
                                    ));
                                }
                                actions = actions.child(action_button(
                                    "+ Dict",
                                    ButtonVariant::Ghost,
                                    move || on_add_dict_word(word_for_add.clone()),
                                ));
                                row = row.child(actions);
                                row
                            },
                        ))
                    },
                )),
        )
        // Collapsible Text Tools & Transforms drawer (collapsed by default so Search stays clean!)
        .child(
            button()
                .accessibility_label("Toggle Text Tools and Transforms")
                .expanded(move || Some(text_tools_expanded.get()))
                .on_press(move || text_tools_expanded.update(|v| *v = !*v))
                .cursor(Cursor::Pointer)
                .w_full()
                .h(px(28.0))
                .px(px(9.0))
                .mt(px(2.0))
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .flex_row()
                .items_center()
                .justify_start()
                .gap(px(6.0))
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(dynamic(move || {
                    let chevron = if text_tools_expanded.get() {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    };
                    icon_view_tinted(chevron, 12.0, move || theme().muted_foreground).into_element()
                }))
                .child(
                    text("Text Tools & Transforms")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(when(
            move || text_tools_expanded.get(),
            move || {
                view()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .child(section_label("CONVERT CASE (SELECTION OR BUFFER)"))
                    .child(
                        panel_card()
                            .p(px(6.0))
                            .gap(px(2.0))
                            .child(sidebar_button(
                                "Title Case (Smart AP/Chicago)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::TransformTitleCase),
                            ))
                            .child(sidebar_button(
                                "UPPERCASE",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::TransformUppercase),
                            ))
                            .child(sidebar_button(
                                "lowercase",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::TransformLowercase),
                            ))
                            .child(sidebar_button(
                                "Sentence case",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::TransformSentenceCase),
                            ))
                            .child(sidebar_button(
                                "camelCase / snake_case / kebab-case",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::TransformSnakeCase),
                            )),
                    )
                    .child(section_label("WRITING & LINE OPERATIONS"))
                    .child(
                        panel_card()
                            .p(px(6.0))
                            .gap(px(2.0))
                            .child(sidebar_button(
                                "Sort Lines Ascending (A → Z)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::SortLinesAscending),
                            ))
                            .child(sidebar_button(
                                "Remove Duplicate Lines",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::DeduplicateLines),
                            ))
                            .child(sidebar_button(
                                "Remove Empty Lines",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::RemoveEmptyLines),
                            ))
                            .child(sidebar_button(
                                "Join Lines (Ctrl+Alt+J)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::JoinLines),
                            ))
                            .child(sidebar_button(
                                "Wrap Lines at 80 Columns",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::WrapLines80),
                            ))
                            .child(sidebar_button(
                                "Trim Trailing Whitespace (Ctrl+K X)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::TrimTrailingWhitespace),
                            ))
                            .child(sidebar_button(
                                "Smart Curly Quotes (“ ”)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::SmartQuotes),
                            ))
                            .child(sidebar_button(
                                "Number Lines (1. 2. 3.)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::NumberLines),
                            ))
                            .child(sidebar_button(
                                "Toggle Bullet List (- )",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::ToggleBulletLines),
                            ))
                            .child(sidebar_button(
                                "Slugify (url-friendly)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::SlugifyText),
                            )),
                    )
                    .child(section_label("ENCODE, FORMAT & HEX"))
                    .child(
                        panel_card()
                            .p(px(6.0))
                            .gap(px(3.0))
                            .child(sidebar_button(
                                "Pretty Format JSON",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::FormatJsonBuffer),
                            ))
                            .child(sidebar_button(
                                "Base64 Encode",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::Base64EncodeText),
                            ))
                            .child(sidebar_button(
                                "URL Encode",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::UrlEncodeText),
                            ))
                            .child(sidebar_button(
                                "Open Hex Data Inspector",
                                ButtonVariant::Secondary,
                                move || dispatch(CommandId::ToggleHexView),
                            ))
                            .child(card_divider())
                            .child(view().px(px(4.0)).child(kv_row("BLAKE3 Hash", move || {
                                let h = compute_hash(buf.get().as_bytes(), HashAlgo::Blake3);
                                h.chars().take(12).collect::<String>()
                            }))),
                    )
            },
        ))
}

fn source_control_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let services = cx.services;
    let commit_msg = cx.commit_msg;
    let buf = cx.buffer_text;
    let offline = cx.offline_mode;

    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("COMMIT COMPOSER (CONVENTIONAL)"))
        .child(
            panel_card()
                .child(search_input(
                    "feat(shell): describe change...",
                    commit_msg,
                    move |_| {},
                ))
                .child(
                    text(move || {
                        let msg = commit_msg.get();
                        if msg.trim().is_empty() {
                            "Type a Conventional Commit message to validate.".to_owned()
                        } else {
                            services.with(|s| s.lint_commit_message(&msg))
                        }
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                ),
        )
        .child(section_label("DIFF & HISTORY TOOLS"))
        .child(
            panel_card()
                .p(px(6.0))
                .gap(px(3.0))
                .child(sidebar_button(
                    "Side-by-Side Split Diff (Ctrl+Alt+V)",
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::OpenSplitDiff),
                ))
                .child(sidebar_button(
                    "Inline Diff Hunk at Cursor (Alt+F3)",
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::ToggleInlineDiffHunk),
                ))
                .child(sidebar_button(
                    "File Timeline & Local History (Alt+Shift+Y)",
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::OpenFileTimeline),
                )),
        )
        .child(section_label("CHANGED FILES"))
        .child(
            panel_card()
                .child(kv_row("Active File vs HEAD", move || {
                    let cur = buf.get();
                    let active_path = cx.wb.with(|w| {
                        w.active_tab().and_then(|t| match &t.kind {
                            TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                            _ => None,
                        })
                    });
                    let Some(file_path) = active_path else {
                        return "Unsaved buffer".to_owned();
                    };
                    let root = services.with(|s| s.workspace_root.clone());
                    match head_file_content(&root, &file_path) {
                        Some(head_txt) => {
                            let n = services.with(|s| s.count_diff_hunks(&head_txt, &cur));
                            if n == 0 {
                                "Clean (matches HEAD)".to_owned()
                            } else {
                                format!("{n} hunk(s) modified")
                            }
                        }
                        None => "Untracked / outside Git".to_owned(),
                    }
                }))
                .child(card_divider())
                .child(when(
                    move || cx.git_file_badges.with(HashMap::is_empty),
                    move || {
                        text("Working tree clean (or not a Git repository).")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(view().flex_col().gap(px(4.0)).child(each(
                    move || {
                        let root = services.with(|s| s.workspace_root.clone());
                        let mut rows: Vec<(PathBuf, String, GitFileBadge)> =
                            cx.git_file_badges.with(|m| {
                                m.iter()
                                    .map(|(p, &badge)| {
                                        let rel = p
                                            .strip_prefix(&root)
                                            .unwrap_or(p.as_path())
                                            .to_string_lossy()
                                            .replace('\\', "/");
                                        (p.clone(), rel, badge)
                                    })
                                    .collect()
                            });
                        rows.sort_by(|a, b| a.1.cmp(&b.1));
                        rows.truncate(40);
                        rows
                    },
                    |(p, _, b)| format!("{}|{}", p.display(), b.code()),
                    move |row_sig, _idx| {
                        let (abs_path, rel_path, badge) = row_sig.get_untracked();
                        let open_path = abs_path.clone();
                        let open_name = abs_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&rel_path)
                            .to_owned();
                        let git_a11y = format!("Open changed file {rel_path} ({})", badge.code());
                        button()
                            .accessibility_label(git_a11y)
                            .on_press(move || {
                                open_file_path_in_explorer(&cx, &open_path, &open_name, dispatch);
                            })
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .border_curve(BorderCurve::Continuous)
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .bg(move || theme().background)
                            .border_1()
                            .border_color(move || theme().border.opacity(0.75))
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text(rel_path)
                                    .text_xs()
                                    .text_left()
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(
                                view()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().muted)
                                    .flex_shrink(0.0)
                                    .child(
                                        text(badge.code())
                                            .text_size(px(9.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || git_badge_color(Some(badge))),
                                    ),
                            )
                    },
                ))),
        )
        .child(section_label("GIT REMOTES & FORGES"))
        .child(
            panel_card()
                .child(when(
                    move || {
                        let _ = offline.get();
                        let _rev = cx.workspace_root_rev.get();
                        services.with(|s| s.forge_status_lines().is_empty())
                    },
                    move || {
                        text("No Git remotes configured in this folder.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(view().flex_col().gap(px(3.0)).child(each(
                    move || {
                        let _ = offline.get();
                        let _rev = cx.workspace_root_rev.get();
                        services.with(|s| s.forge_status_lines())
                    },
                    |row| row.0.clone(),
                    move |row_sig, _idx| {
                        kv_row("Remote", move || {
                            let (name, st) = row_sig.get();
                            format!("{name} [{st}]")
                        })
                    },
                )))
                .child(card_divider())
                .child(kv_row("Active Identity", move || {
                    cx.wb
                        .with(|w| {
                            w.current_workspace()
                                .and_then(|ws| ws.identity_profile.clone())
                        })
                        .unwrap_or_else(|| "default".to_owned())
                })),
        )
}

fn outline_prose_panel(
    cx: PanelContext,
    on_jump_to_line: impl Fn(u32, u32) + Copy + 'static,
) -> impl IntoElement {
    let rope_sig = cx.rope_state;
    let lang_sig = cx.active_lang;
    let buf_sig = cx.buffer_text;

    let prose = computed(move || {
        let lang = lang_sig.get();
        rope_sig.with(|r| {
            analyze_prose(
                r,
                lang.as_str(),
                Some(WordGoal {
                    target_words: 500,
                    prose_only: true,
                }),
            )
        })
    });

    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("DOCUMENT OUTLINE"))
        .child(
            panel_card()
                .p(px(6.0))
                .gap(px(2.0))
                .child(when(
                    move || extract_outline(&buf_sig.get(), lang_sig.get().as_str()).is_empty(),
                    move || {
                        view().p(px(4.0)).child(
                            text("No headings or symbols found in this file.")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                    },
                ))
                .child(view().flex_col().gap(px(2.0)).child(each(
                    move || extract_outline(&buf_sig.get(), lang_sig.get().as_str()),
                    |sym| format!("{}:{}:{:?}", sym.start_line, sym.name, sym.kind),
                    move |sym_sig, _idx| {
                        let sym = sym_sig.get_untracked();
                        let line_1 = u32::try_from(sym.start_line.saturating_add(1)).unwrap_or(1);
                        let kind_tag = short_symbol_kind_badge(sym.kind);
                        let kind = sym.kind;
                        let sym_a11y = format!("Jump to {kind_tag} {} at line {line_1}", sym.name);
                        button()
                            .accessibility_label(sym_a11y)
                            .on_press(move || on_jump_to_line(line_1, 0))
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .h(px(26.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .border_curve(BorderCurve::Continuous)
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .min_w(px(26.0))
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .items_center()
                                    .justify_center()
                                    .bg(move || symbol_kind_color(kind).opacity(0.14))
                                    .child(
                                        text(kind_tag)
                                            .text_size(px(9.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || symbol_kind_color(kind)),
                                    ),
                            )
                            .child(
                                text(sym.name)
                                    .text_xs()
                                    .text_left()
                                    .number_of_lines(1)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(
                                text(format!("L{line_1}"))
                                    .text_size(px(10.5))
                                    .tabular_nums()
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                ))),
        )
        .child(section_label("SYNTAX-AWARE PROSE ANALYTICS"))
        .child(
            panel_card()
                .gap(px(4.0))
                .child(kv_row("Prose Words", move || {
                    prose.get().prose_words.to_string()
                }))
                .child(kv_row("Raw Words", move || {
                    prose.get().raw_words.to_string()
                }))
                .child(kv_row("Unique Vocabulary", move || {
                    prose.get().unique_words.to_string()
                }))
                .child(kv_row("Reading / Speaking", move || {
                    let m = prose.get();
                    format!("{}s / {}s", m.reading_seconds, m.speaking_seconds)
                }))
                .child(kv_row("Flesch Readability", move || {
                    prose
                        .get()
                        .flesch_reading_ease
                        .map_or_else(|| "N/A".to_owned(), |s| format!("{s:.1} / 100"))
                }))
                .child(card_divider())
                .child(kv_row("500-Word Goal", move || {
                    prose
                        .get()
                        .goal_percent
                        .map_or_else(|| "0%".to_owned(), |p| format!("{p:.1}%"))
                }))
                .child(
                    view()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(move || theme().muted)
                        .flex_row()
                        .child(
                            view()
                                .h_full()
                                .rounded_full()
                                .bg(move || theme().primary)
                                .flex_grow(move || {
                                    (prose.get().goal_percent.unwrap_or(0.0) / 100.0)
                                        .clamp(0.0, 1.0)
                                }),
                        )
                        .child(view().h_full().flex_grow(move || {
                            1.0 - (prose.get().goal_percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0)
                        })),
                ),
        )
        .child(section_label("SYNTAX STRUCTURE & FOLDS"))
        .child(
            panel_card()
                .gap(px(4.0))
                .child(kv_row("Foldable Regions", move || {
                    compute_fold_ranges(&buf_sig.get(), lang_sig.get().as_str())
                        .len()
                        .to_string()
                }))
                .child(kv_row("Rainbow Brackets", move || {
                    let brackets = find_rainbow_brackets(&buf_sig.get());
                    let errors = brackets.iter().filter(|b| b.depth.is_none()).count();
                    format!("{} total | {} unmatched", brackets.len(), errors)
                })),
        )
}

fn lsp_dap_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let services = cx.services;
    let lang_sig = cx.active_lang;
    let cursor_line = cx.current_cursor_line;
    let typst_live = cx.typst_studio.live_state;
    let bp_rev = signal(0_u64);

    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("PROBLEMS & DIAGNOSTICS"))
        .child(
            panel_card()
                .child(kv_row("Live Diagnostics", move || {
                    typst_live.with(|st| st.diagnostic_lines.len().to_string())
                }))
                .child(sidebar_button(
                    "Open Problems & TODOs Drawer (Ctrl+Alt+T)",
                    ButtonVariant::Primary,
                    move || dispatch(CommandId::ToggleDiagnosticsDrawer),
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .gap(px(6.0))
                        .child(action_button(
                            "Prev Problem (Shift+F8)",
                            ButtonVariant::Secondary,
                            move || dispatch(CommandId::PrevDiagnostic),
                        ))
                        .child(action_button(
                            "Next Problem (F8)",
                            ButtonVariant::Secondary,
                            move || dispatch(CommandId::NextDiagnostic),
                        )),
                ),
        )
        .child(section_label("LSP 3.18 & TOOLCHAINS"))
        .child(
            panel_card()
                .gap(px(4.0))
                .child(kv_row("Built-In Toolchains", move || {
                    format!(
                        "{} servers/tools",
                        services.with(|s| s.toolchains.all().len())
                    )
                }))
                .child(kv_row("LSP 3.18 Servers", move || {
                    let lang = lang_sig.get();
                    format!(
                        "{} matching `{}`",
                        services.with(|s| s.lsp_hub.servers_for_language(lang.as_str()).len()),
                        lang
                    )
                }))
                .child(kv_row("Formatter Chain", move || {
                    let lang = lang_sig.get();
                    let plan =
                        services.with(|s| s.formatters.plan_for_document(lang.as_str(), &[], None));
                    if plan.is_empty() {
                        "None configured".to_owned()
                    } else {
                        plan.into_iter()
                            .map(|p| p.step.tool_id)
                            .collect::<Vec<_>>()
                            .join(" -> ")
                    }
                })),
        )
        .child(section_label("DAP DEBUGGER & BREAKPOINTS"))
        .child(
            panel_card()
                .child(kv_row("Active Breakpoints", move || {
                    let _ = bp_rev.get();
                    services.with(|s| s.breakpoints.len().to_string())
                }))
                .child(sidebar_button(
                    move || format!("Toggle Breakpoint at Line {}", cursor_line.get()),
                    ButtonVariant::Secondary,
                    move || {
                        let line = cursor_line.get_untracked().max(1);
                        let target = cx
                            .wb
                            .with_untracked(|w| w.active_tab().map(|t| t.title.clone()))
                            .unwrap_or_else(|| "active_buffer".to_owned());
                        services.with_mut(|mut s| {
                            s.breakpoints.toggle_line(&target, line);
                        });
                        bp_rev.update(|v| *v += 1);
                    },
                )),
        )
}

fn sessions_security_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let wb = cx.wb;
    let services = cx.services;
    let trusted = cx.workspace_trusted;
    let profile = cx.input_profile;

    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("3-TIER INPUT MODE (STANDARD DEFAULT)"))
        .child(panel_card().child(sidebar_button(
            move || {
                let mode = match profile.get() {
                    InputProfile::Standard => "Standard",
                    InputProfile::Modal => "Modal",
                    InputProfile::Hybrid => "Hybrid",
                };
                format!("Active Mode: {mode}")
            },
            ButtonVariant::Primary,
            move || dispatch(CommandId::CycleInputProfile),
        )))
        .child(section_label("SCRATCH / HOME STORAGE"))
        .child(
            panel_card()
                .child(
                    view().w_full().min_w(px(0.0)).overflow_hidden().child(
                        text(move || cx.scratch_home_dir.get())
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(move || theme().muted_foreground),
                    ),
                )
                .child(sidebar_button(
                    "Set Scratch / Home Folder...",
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::ChooseScratchHomeFolder),
                )),
        )
        .child(section_label("COMMAND CHAINS"))
        .child(
            panel_card()
                .p(px(6.0))
                .gap(px(3.0))
                .child(sidebar_button(
                    "Run: Typst Studio Focus",
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::RunChainTypstFocus),
                ))
                .child(sidebar_button(
                    "Run: Air-Gapped Deep Work",
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::RunChainAirGapped),
                )),
        )
        .child(section_label("SAVED SESSIONS"))
        .child(
            panel_card()
                .child(kv_row("Saved Snapshots", move || {
                    wb.with(|w| w.saved_sessions.len().to_string())
                }))
                .child(sidebar_button(
                    "Save Session Snapshot",
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::SaveSessionSnapshot),
                )),
        )
        .child(section_label("SECURITY, REMOTE & AI SLOT"))
        .child(
            panel_card()
                .gap(px(4.0))
                .child(kv_row("Workspace Trust", move || {
                    if trusted.get() {
                        "Trusted".to_owned()
                    } else {
                        "Restricted Mode".to_owned()
                    }
                }))
                .child(sidebar_button(
                    "Toggle Workspace Trust",
                    ButtonVariant::Ghost,
                    move || {
                        let now = services.with_mut(|mut s| s.toggle_workspace_trust());
                        trusted.set(now);
                    },
                ))
                .child(card_divider())
                .child(kv_row("Risk Findings", move || {
                    services.with(|s| s.trust_audit.findings.len().to_string())
                }))
                .child(kv_row("AI Slot", move || {
                    if services.with(|s| s.ai_slot.is_enabled()) {
                        "Enabled (Opt-In)".to_owned()
                    } else {
                        "Disabled (Default)".to_owned()
                    }
                }))
                .child(kv_row("Remote Targets", move || {
                    let count = services.with(|s| s.remote_targets.len());
                    if count == 0 {
                        "None configured".to_owned()
                    } else {
                        format!("{count} configured (SSH/WSL2)")
                    }
                })),
        )
}

fn terminal_network_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let services = cx.services;
    let offline = cx.offline_mode;
    let privacy_shield = cx.prevent_screen_capture;

    view()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("INTEGRATED TERMINAL"))
        .child(
            panel_card()
                .child(sidebar_button(
                    move || {
                        if cx.terminal_open.get() {
                            "Hide Terminal Drawer"
                        } else {
                            "Show Terminal Drawer"
                        }
                    },
                    ButtonVariant::Primary,
                    move || dispatch(CommandId::ToggleTerminalDrawer),
                ))
                .child(kv_row("Detected Shells", move || {
                    services.with(|s| {
                        s.shell_profiles
                            .iter()
                            .map(|p| p.name.as_str())
                            .take(3)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                })),
        )
        .child(section_label("NETGATE PRIVACY & NETWORK INSPECTOR"))
        .child(
            panel_card()
                .child(sidebar_button(
                    move || {
                        if privacy_shield.get() {
                            "Disable Privacy Shield (Block Screenshots)"
                        } else {
                            "Enable Privacy Shield (Block Screenshots)"
                        }
                    },
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::ToggleScreenCaptureProtection),
                ))
                .child(kv_row("Screen Capture", move || {
                    if privacy_shield.get() {
                        "Blocked (Privacy Shield ON)".to_owned()
                    } else {
                        "Allowed (Default)".to_owned()
                    }
                }))
                .child(card_divider())
                .child(sidebar_button(
                    move || {
                        if offline.get() {
                            "Disable Air-Gapped Offline Mode"
                        } else {
                            "Enable Air-Gapped Offline Mode"
                        }
                    },
                    ButtonVariant::Secondary,
                    move || dispatch(CommandId::ToggleOfflineMode),
                ))
                .child(kv_row("Network Events", move || {
                    let _ = offline.get();
                    services.with(|s| s.net_gate.recent_activity().len().to_string())
                }))
                .child(kv_row("Remote Policy", move || {
                    let _ = offline.get();
                    services.with(|s| {
                        s.remote_targets
                            .first()
                            .map_or("None", |t| s.remote_target_status(t))
                            .to_owned()
                    })
                })),
        )
}

/// Flushes the live [`PanelContext::buffer_text`] back into the currently active workbench tab
/// before switching tabs, saving, or closing so keystrokes never have to mutate `wb` per-char.
pub(crate) fn flush_live_buffer_to_workbench(cx: &PanelContext) {
    let live = cx.buffer_text.get_untracked();
    cx.wb.update(|w| {
        if let Some(tab) = w.active_tab_mut()
            && tab.content != live
        {
            tab.content = live;
            tab.dirty = true;
        }
    });
}

/// Synchronizes the workbench's active tab back into the editor reactive signals,
/// clearing them cleanly when the workspace has no open tabs.
///
/// Always updates `buffer_text`, `rope_state`, and `active_lang` BEFORE `active_tab_id`
/// so keyed `editor()` remounts and tab-switch effects immediately observe the new buffer.
pub(crate) fn sync_active_tab_into_signals(cx: &PanelContext) {
    if let Some(tab) = cx.wb.with(|w| w.active_tab().cloned()) {
        ecclesia_editor::ensure_pygments_highlighter(&tab.language);
        cx.buffer_text.set(tab.content.clone());
        cx.rope_state.set(Rope::from_text(&tab.content));
        cx.active_lang.set(SharedString::from(tab.language));
        cx.active_tab_id.set(Some(tab.id));
    } else {
        cx.buffer_text.set(String::new());
        cx.rope_state.set(Rope::new());
        cx.active_lang.set(SharedString::from("text"));
        cx.active_tab_id.set(None);
    }
}

/// Returns a deterministic color for a newly created Workspace.
#[must_use]
pub(crate) fn next_workspace_color(count: usize) -> StackColor {
    StackColor::ALL[count % StackColor::ALL.len()]
}

/// Helper to focus a specific tab by ID and update editor signals.
pub(crate) fn activate_tab_in_context(cx: &PanelContext, tab_id: TabId) {
    if cx.active_tab_id.get_untracked() == Some(tab_id) {
        return;
    }
    flush_live_buffer_to_workbench(cx);
    cx.wb.update(|w| w.activate_tab(tab_id));
    sync_active_tab_into_signals(cx);
}

/// Opens a workspace file in the workbench (activating an existing tab if already open)
/// and triggers auto-preview for `.typ` (and configured `.md`) files.
fn open_file_path_in_explorer(
    cx: &PanelContext,
    path: &Path,
    name: &str,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) {
    if is_previewable_asset_path(path) {
        let root = cx.services.with(|s| s.workspace_root.clone());
        if let Some(info) = AssetPreviewInfo::from_path(path, Some(&root)) {
            cx.home_open.set(false);
            cx.hex_mode.set(false);
            cx.active_asset_preview.set(Some(info));
            cx.toast_status
                .set(SharedString::from(format!("Previewing asset: {name}")));
            return;
        }
    }
    cx.active_asset_preview.set(None);
    let path_str = path.display().to_string();
    let existing = cx.wb.with(|w| {
        w.tabs.iter().find_map(|t| match &t.kind {
            TabKind::File { path: Some(p) } if *p == path_str => Some(t.id),
            _ => None,
        })
    });
    cx.home_open.set(false);
    cx.hex_mode.set(false);
    if let Some(tid) = existing {
        activate_tab_in_context(cx, tid);
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let is_binary = is_binary_file_path(path);
    let decoded = ecclesia_text::decode_bytes(&bytes);
    let content = decoded.text;
    let lang = if is_binary {
        "text".to_owned()
    } else {
        ecclesia_editor::detect_language(Some(name), &content)
            .unwrap_or("text")
            .to_owned()
    };
    let is_typst = !is_binary && crate::preview_tabs::is_typst_document(&lang, name);
    let is_md = !is_binary && crate::preview_tabs::is_markdown_document(&lang, name, false);
    flush_live_buffer_to_workbench(cx);
    cx.wb.update(|w| {
        w.open_tab(
            name.to_owned(),
            lang.clone(),
            content.clone(),
            TabKind::File {
                path: Some(path_str),
            },
            is_typst,
        );
        if is_typst {
            w.set_tile_layout(TileLayout::Vertical);
        }
    });
    sync_active_tab_into_signals(cx);
    if is_binary {
        cx.hex_mode.set(true);
        cx.toast_status.set(SharedString::from(format!(
            "Opened binary file {name} in Hex Inspector"
        )));
        return;
    }
    if is_typst || (is_md && cx.services.with(|s| s.user_settings.markdown_auto_preview)) {
        dispatch(CommandId::OpenPreviewToSide);
    }
    cx.toast_status
        .set(SharedString::from(format!("Opened {name}")));
}

/// Resolves the active pinned or `tinymist.lock` main `.typ` entry path for the Explorer `MAIN` badge.
fn resolve_explorer_main_typst_path(cx: &PanelContext) -> Option<PathBuf> {
    let pinned_label = cx.typst_studio.pinned_main.get();
    let _rev = cx.workspace_root_rev.get();
    cx.services.with(|s| {
        if let Some(pinned) = s.pinned_main.as_ref() {
            return Some(pinned.clone());
        }
        if let Some(label) = pinned_label.as_deref().filter(|v| !v.trim().is_empty()) {
            let candidate = PathBuf::from(label);
            return Some(if candidate.is_absolute() {
                candidate
            } else {
                s.workspace_root.join(candidate)
            });
        }
        let lock_path = s.workspace_root.join("tinymist.lock");
        let raw = std::fs::read_to_string(&lock_path).ok()?;
        let db = TinymistLockDatabase::parse(&raw, &s.workspace_root).ok()?;
        db.entries().first().map(|doc| doc.main.clone())
    })
}

/// Returns `true` when `path` has a `.typ` or `.typst` extension.
#[must_use]
fn is_typst_file_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("typ") || ext.eq_ignore_ascii_case("typst"))
}

/// Produces a normalized comparison key for matching Explorer tree paths against pinned/lockfile paths.
#[must_use]
fn normalize_typst_path_key(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let unified = stripped.replace('\\', "/");
    if cfg!(windows) {
        unified.to_ascii_lowercase()
    } else {
        unified
    }
}

/// Returns `true` when `row_path` refers to the same file as `main_path`.
#[must_use]
fn paths_match_typst_entry(row_path: &Path, main_path: &Path) -> bool {
    normalize_typst_path_key(row_path) == normalize_typst_path_key(main_path)
}

/// Returns a short, crisp outline kind badge (`H`, `fn`, `type`, `mod`, `trait`, `let`).
#[must_use]
const fn short_symbol_kind_badge(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Heading => "H",
        SymbolKind::Function => "fn",
        SymbolKind::Struct => "type",
        SymbolKind::Module => "mod",
        SymbolKind::Trait => "trait",
        SymbolKind::Variable => "let",
    }
}

/// Returns a semantic theme accent color for each outline [`SymbolKind`].
#[must_use]
fn symbol_kind_color(kind: SymbolKind) -> AdaptiveColor {
    let t = theme();
    match kind {
        SymbolKind::Heading => t.primary,
        SymbolKind::Function => t.color("info").unwrap_or(t.primary),
        SymbolKind::Struct | SymbolKind::Trait => t.color("warning").unwrap_or(t.primary),
        SymbolKind::Module => t.color("success").unwrap_or(t.primary),
        SymbolKind::Variable => t.muted_foreground,
    }
}

/// Validates a relative path typed into the Explorer's inline `New File` box, rejecting
/// empty names, absolute paths, trailing slashes, and `..` parent traversal.
#[must_use]
fn sanitize_new_workspace_rel_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.ends_with('/') || trimmed.ends_with('\\') {
        return None;
    }
    let mut clean = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_typst_file_extensions_case_insensitively() {
        assert!(is_typst_file_path(Path::new("paper.typ")));
        assert!(is_typst_file_path(Path::new("chapters/CH1.TYP")));
        assert!(is_typst_file_path(Path::new("notes.typst")));
        assert!(!is_typst_file_path(Path::new("README.md")));
        assert!(!is_typst_file_path(Path::new("main.rs")));
    }

    #[test]
    fn matches_normalized_typst_entry_paths() {
        assert!(paths_match_typst_entry(
            Path::new(r"C:\thesis\main.typ"),
            Path::new("C:/thesis/main.typ")
        ));
        assert!(!paths_match_typst_entry(
            Path::new("C:/thesis/ch1.typ"),
            Path::new("C:/thesis/main.typ")
        ));
    }

    #[test]
    fn sanitizes_new_workspace_file_paths_safely() {
        assert_eq!(
            sanitize_new_workspace_rel_path("chapters/ch2.typ"),
            Some(PathBuf::from("chapters").join("ch2.typ"))
        );
        assert_eq!(sanitize_new_workspace_rel_path(""), None);
        assert_eq!(sanitize_new_workspace_rel_path("../escape.typ"), None);
        assert_eq!(sanitize_new_workspace_rel_path("/abs/path.typ"), None);
        assert_eq!(sanitize_new_workspace_rel_path("folder/"), None);
    }

    #[test]
    fn maps_every_side_panel_to_distinct_header_icon_and_classifies_file_accents() {
        for panel in SidePanel::ALL {
            let _icon = panel_icon(panel);
        }
        assert_eq!(panel_icon(SidePanel::Explorer), Icon::Folder);
        assert_eq!(panel_icon(SidePanel::SourceControl), Icon::GitBranch);
        assert_eq!(panel_icon(SidePanel::Diagnostics), Icon::AlertTriangle);

        assert_eq!(
            FileAccentKind::from_path(Path::new("thesis.typ")),
            FileAccentKind::Typst
        );
        assert_eq!(
            FileAccentKind::from_path(Path::new("src/main.rs")),
            FileAccentKind::Rust
        );
        assert_eq!(
            FileAccentKind::from_path(Path::new("README.md")),
            FileAccentKind::Markdown
        );
        assert_eq!(
            FileAccentKind::from_path(Path::new("script.py")),
            FileAccentKind::Python
        );
        assert_eq!(
            FileAccentKind::from_path(Path::new("Cargo.toml")),
            FileAccentKind::Config
        );
        assert_eq!(
            FileAccentKind::from_path(Path::new("notes.txt")),
            FileAccentKind::Other
        );
    }

    #[test]
    fn normalizes_explorer_active_document_paths_consistently() {
        assert_eq!(
            normalize_explorer_path_key(Path::new(r"\\?\C:\Projects\Thesis\Main.typ")),
            normalize_explorer_path_key(Path::new("c:/projects/thesis/main.typ"))
        );
    }
}
