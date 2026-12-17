//! Interactive drawers for all 10 built-in Vivaldi-inspired Side Panels wired to real backend crates.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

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
    ButtonVariant, action_button, bar_tooltip, close_hover_red, close_x_button, pill_badge,
    search_input, sidebar_button,
};
use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::commands::CommandId;
use crate::services::{FolderTreeRow, NoteSummaryItem, ServiceHandle, is_binary_file_path};
use crate::typst_modals::{AssetPreviewInfo, is_previewable_asset_path};
use crate::typst_studio::{
    TypstExportAction, TypstStudioAction, TypstStudioContext, typst_studio_view,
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
) -> impl IntoElement {
    let cx_body = cx;
    let is_floating = move || cx.wb.with(|w| w.panel_behavior == PanelBehavior::Floating);

    view()
        .w(move || px(width_px.get()))
        .flex_col()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().border)
        .style_when(is_floating, |s| s.border_1().rounded(px(8.0)))
        // Drawer Header Row
        .child(
            view()
                .px(px(12.0))
                .py(px(8.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(move || cx.active_panel.get().map_or("PANEL", SidePanel::heading))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .on_press(move || dispatch(CommandId::TogglePanelFloating))
                        .accessibility_label("Toggle Docked or Floating Sidebar")
                        .tooltip(bar_tooltip("Toggle Docked vs Floating Sidebar"))
                        .cursor(Cursor::Pointer)
                        .h(px(22.0))
                        .px(px(6.0))
                        .rounded(px(4.0))
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(move || {
                                if cx.wb.with(|w| w.panel_behavior == PanelBehavior::Floating) {
                                    "Floating"
                                } else {
                                    "Docked"
                                }
                            })
                            .text_size(px(10.5))
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(close_x_button(
                    "Hide Sidebar (F4)",
                    22.0,
                    11.0,
                    4.0,
                    move || dispatch(CommandId::ToggleSidePanel),
                )),
        )
        // Scrollable Drawer Body
        .child(
            scroll().smooth_wheel(true).flex_1().child(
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

fn section_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn kv_row(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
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
                .text_color(move || theme().foreground),
        )
}

fn explorer_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let cx_tree = cx;
    let cx_header = cx;
    let cx_main = cx;
    let cx_create = cx;

    let new_file_open = signal(false);
    let new_file_name = signal(String::new());
    let new_folder_open = signal(false);
    let new_folder_name = signal(String::new());
    let samples_expanded = signal(false);
    let rename_target: Signal<Option<PathBuf>> = signal(None);
    let rename_input: Signal<String> = signal(String::new());
    let delete_confirm_target: Signal<Option<PathBuf>> = signal(None);

    let active_main_typst = computed(move || resolve_explorer_main_typst_path(&cx_main));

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

    let compact_hdr_btn = |label: &'static str, tip: &'static str, on_press: Box<dyn Fn()>| {
        button()
            .on_press(on_press)
            .accessibility_label(tip)
            .tooltip(bar_tooltip(tip))
            .cursor(Cursor::Pointer)
            .h(px(22.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .items_center()
            .justify_center()
            .bg(move || theme().secondary)
            .border_1()
            .border_color(move || theme().border)
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.opacity(0.84))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(
                text(label)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().secondary_foreground),
            )
    };

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(move || {
                        let _rev = cx_header.workspace_root_rev.get();
                        let name = cx_header.services.with(|s| s.workspace_folder_name());
                        format!("WORKSPACE: {}", name.to_uppercase())
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().muted_foreground)
                    .min_w(px(0.0))
                    .flex_1(),
                )
                .child(compact_hdr_btn(
                    "+File",
                    "New File in Workspace",
                    Box::new(move || {
                        new_folder_open.set(false);
                        let opening = !new_file_open.get_untracked();
                        new_file_open.set(opening);
                        if opening && new_file_name.with_untracked(String::is_empty) {
                            new_file_name.set("untitled.typ".to_owned());
                        }
                    }),
                ))
                .child(compact_hdr_btn(
                    "+Dir",
                    "New Folder in Workspace",
                    Box::new(move || {
                        new_file_open.set(false);
                        let opening = !new_folder_open.get_untracked();
                        new_folder_open.set(opening);
                        if opening && new_folder_name.with_untracked(String::is_empty) {
                            new_folder_name.set("notes".to_owned());
                        }
                    }),
                ))
                .child(compact_hdr_btn(
                    "↻",
                    "Refresh Explorer",
                    Box::new(move || {
                        cx_header.workspace_root_rev.update(|r| *r += 1);
                    }),
                ))
                .child(compact_hdr_btn(
                    "⊟",
                    "Collapse All Folders",
                    Box::new(move || {
                        cx_header.expanded_dirs.update(HashSet::clear);
                    }),
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    button()
                        .on_press(move || dispatch(CommandId::OpenFolderFromDisk))
                        .accessibility_label("Open Folder (Ctrl+K O)")
                        .tooltip(bar_tooltip("Open Folder from Disk (Ctrl+K O)"))
                        .cursor(Cursor::Pointer)
                        .flex_1()
                        .h(px(26.0))
                        .px(px(7.0))
                        .rounded(px(5.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(icon_view(Icon::Folder, 11.0))
                        .child(
                            text("Open Folder")
                                .text_size(px(11.0))
                                .text_color(move || theme().secondary_foreground),
                        ),
                )
                .child(
                    button()
                        .on_press(move || dispatch(CommandId::OpenScratchHomeFolder))
                        .accessibility_label("Open Scratch Home Folder")
                        .tooltip(bar_tooltip("Switch Explorer to your Scratch / Home Folder"))
                        .cursor(Cursor::Pointer)
                        .h(px(26.0))
                        .px(px(7.0))
                        .rounded(px(5.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(icon_view(Icon::Home, 11.0))
                        .child(
                            text("Scratch")
                                .text_size(px(11.0))
                                .text_color(move || theme().secondary_foreground),
                        ),
                ),
        )
        .child(when(
            move || new_file_open.get(),
            move || {
                view()
                    .p(px(6.0))
                    .rounded(px(6.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        input()
                            .value(move || new_file_name.get())
                            .on_change(move |val: &str| new_file_name.set(val.to_owned()))
                            .on_submit(move |_: &str| submit_new_file())
                            .placeholder("chapter.typ or notes.md")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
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
                view()
                    .p(px(6.0))
                    .rounded(px(6.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        input()
                            .value(move || new_folder_name.get())
                            .on_change(move |val: &str| new_folder_name.set(val.to_owned()))
                            .on_submit(move |_: &str| submit_new_folder())
                            .placeholder("folder name (e.g. drafts)")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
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
                view()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .gap_1()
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
        .child(view().flex_col().gap_1().child(each(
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
                let indent_px = 8.0 + (row.depth as f32) * 12.0;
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

                let is_main_typst = move || {
                    is_typst_file
                        && active_main_typst.with(|main_opt| {
                            main_opt
                                .as_deref()
                                .is_some_and(|mp| paths_match_typst_entry(&path_for_main_badge, mp))
                        })
                };
                let is_main_typst_for_pin = is_main_typst.clone();

                let main_row_btn = button()
                    .on_press(move || {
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
                    .flex_1()
                    .min_w(px(0.0))
                    .pl(px(indent_px))
                    .pr(px(6.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .justify_start()
                    .gap_1()
                    .hover(|s| s.bg(move || theme().accent))
                    .child(when(
                        move || is_dir,
                        move || {
                            text(move || if row_sig.get().expanded { "▾" } else { "▸" })
                                .text_xs()
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(icon_view(
                        if is_dir { Icon::Folder } else { Icon::FileText },
                        12.0,
                    ))
                    .child(
                        text(move || row_sig.get().name)
                            .text_xs()
                            .text_left()
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_shrink(1.0),
                    )
                    .child(when(is_main_typst, move || {
                        view()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(move || theme().primary)
                            .flex_shrink(0.0)
                            .child(
                                text("MAIN")
                                    .text_size(px(9.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || theme().primary_foreground),
                            )
                    }))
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
                                .px(px(4.0))
                                .py(px(0.5))
                                .rounded(px(3.0))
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
                                        let t = theme();
                                        match badge {
                                            Some(GitFileBadge::Added | GitFileBadge::Untracked) => {
                                                t.color("success").unwrap_or(t.primary)
                                            }
                                            Some(GitFileBadge::Deleted | GitFileBadge::Conflicted) => {
                                                t.destructive
                                            }
                                            Some(GitFileBadge::Modified | GitFileBadge::Renamed) => {
                                                t.color("warning").unwrap_or(t.primary)
                                            }
                                            None => t.muted_foreground,
                                        }
                                    }),
                                )
                        },
                    ));

                let row_hovered = signal(false);
                let path_for_ren_vis = path_for_rename_check.clone();
                let path_for_del_vis = path_for_del_check.clone();
                let show_row_actions = move || {
                    row_hovered.get()
                        || rename_target.with(|t| t.as_ref() == Some(&path_for_ren_vis))
                        || delete_confirm_target.with(|t| t.as_ref() == Some(&path_for_del_vis))
                };

                let show_row_actions_for_pin = show_row_actions.clone();

                view()
                    .w_full()
                    .flex_col()
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap(px(2.0))
                            .on_mouse_enter(move |_: &MouseEvent| row_hovered.set(true))
                            .on_mouse_leave(move |_: &MouseEvent| row_hovered.set(false))
                            .child(main_row_btn)
                            .child(when(
                                move || {
                                    is_typst_file
                                        && (show_row_actions_for_pin() || is_main_typst_for_pin())
                                },
                                move || {
                                    let path_for_pin = path_for_pin_click.clone();
                                    let path_for_sel = path_for_pin_selected.clone();
                                    let pin_a11y =
                                        format!("Pin {name_for_pin_a11y} as Main Typst entry file");
                                    button()
                                        .on_press(move || {
                                            let pin_result = cx_pin.services.with_mut(|mut s| {
                                                let already_pinned = s
                                                    .pinned_main
                                                    .as_deref()
                                                    .is_some_and(|existing| {
                                                        paths_match_typst_entry(
                                                            &path_for_pin,
                                                            existing,
                                                        )
                                                    });
                                                if already_pinned {
                                                    s.pinned_main = None;
                                                    if let Some(lsp) = s.tinymist_lsp.as_ref() {
                                                        let _ = lsp.pin_main(None);
                                                    }
                                                    None
                                                } else {
                                                    let rel =
                                                        s.relative_display_path(&path_for_pin);
                                                    s.pinned_main = Some(path_for_pin.clone());
                                                    if let Some(lsp) = s.tinymist_lsp.as_ref() {
                                                        let _ = lsp.pin_main(Some(&path_for_pin));
                                                    }
                                                    Some(rel)
                                                }
                                            });
                                            cx_pin
                                                .typst_studio
                                                .pinned_main
                                                .set(pin_result.clone());
                                            match pin_result {
                                                Some(rel) => {
                                                    cx_pin.toast_status.set(SharedString::from(
                                                        format!("Pinned Main Typst file: {rel}"),
                                                    ))
                                                }
                                                None => cx_pin.toast_status.set(
                                                    SharedString::from("Unpinned Main Typst file"),
                                                ),
                                            }
                                        })
                                        .accessibility_label(pin_a11y.clone())
                                        .tooltip(bar_tooltip(pin_a11y))
                                        .selected(move || {
                                            let _pin_sig = cx_pin.typst_studio.pinned_main.get();
                                            cx_pin.services.with(|s| {
                                                s.pinned_main.as_deref().is_some_and(|existing| {
                                                    paths_match_typst_entry(&path_for_sel, existing)
                                                })
                                            })
                                        })
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .flex_shrink(0.0)
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(5.0))
                                        .hover(|s| s.bg(move || theme().accent))
                                        .selected_style(|s| {
                                            s.bg(move || theme().secondary)
                                                .border_1()
                                                .border_color(move || theme().primary)
                                        })
                                        .active(|s| s.opacity(0.82))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(icon_view(Icon::Pin, 11.0))
                                },
                            ))
                            .child(when(show_row_actions, move || {
                                let ren_a11y = format!("Rename {name_for_ren_a11y}");
                                let del_a11y = format!("Delete {name_for_del_a11y}");
                                let ren_path = path_for_rename_btn.clone();
                                let ren_init = name_for_rename_init.clone();
                                let del_path = path_for_del_btn.clone();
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
                                            .h(px(20.0))
                                            .px(px(4.0))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(4.0))
                                            .hover(|s| s.bg(move || theme().accent))
                                            .child(
                                                text("Ren")
                                                    .text_size(px(9.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        button()
                                            .accessibility_label(del_a11y.clone())
                                            .tooltip(bar_tooltip(del_a11y))
                                            .cursor(Cursor::Pointer)
                                            .on_press(move || {
                                                rename_target.set(None);
                                                let already = delete_confirm_target
                                                    .with_untracked(|t| t.as_ref() == Some(&del_path));
                                                if already {
                                                    delete_confirm_target.set(None);
                                                } else {
                                                    delete_confirm_target
                                                        .set(Some(del_path.clone()));
                                                }
                                            })
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(4.0))
                                            .hover(|s| s.bg(close_hover_red))
                                            .child(icon_view(Icon::Trash, 10.5)),
                                    )
                            })),
                    )
                    .child(when(
                        move || {
                            rename_target
                                .with(|t| t.as_ref() == Some(&path_for_rename_check))
                        },
                        move || {
                            let old_path = path_for_rename_submit.clone();
                            let commit_rename = move || {
                                let next_name = rename_input.get_untracked().trim().to_owned();
                                if next_name.is_empty()
                                    || next_name.contains('/')
                                    || next_name.contains('\\')
                                    || next_name == "."
                                    || next_name == ".."
                                {
                                    cx_ren.toast_status.set(SharedString::from(
                                        "Enter a valid single filename (no path separators)",
                                    ));
                                    return;
                                }
                                let Some(parent) = old_path.parent() else {
                                    return;
                                };
                                let new_path = parent.join(&next_name);
                                if new_path == old_path {
                                    rename_target.set(None);
                                    return;
                                }
                                if new_path.exists() {
                                    cx_ren.toast_status.set(SharedString::from(format!(
                                        "Target already exists: {next_name}"
                                    )));
                                    return;
                                }
                                // Fire LSP `workspace/willRenameFiles` BEFORE renaming on disk so
                                // Tinymist can update `#import` / `#include` paths automatically.
                                let lsp_edits = cx_ren.services.with(|s| {
                                    s.request_will_rename_workspace_file(&old_path, &new_path)
                                });
                                if let Err(err) = std::fs::rename(&old_path, &new_path) {
                                    cx_ren.toast_status.set(SharedString::from(format!(
                                        "Rename failed: {err}"
                                    )));
                                    return;
                                }
                                let mut updated_imports = 0usize;
                                for (uri, edits) in lsp_edits {
                                    if let Some(target_file) =
                                        crate::file_drop::parse_file_uri(&uri)
                                        && let Ok(raw) = std::fs::read_to_string(&target_file)
                                    {
                                        let patched =
                                            ecclesia_typst::apply_lsp_text_edits(&raw, &edits);
                                        if patched != raw
                                            && std::fs::write(&target_file, &patched).is_ok()
                                        {
                                            updated_imports += 1;
                                        }
                                    }
                                }
                                // Update any open tab pointing to `old_path`.
                                let old_path_str = old_path.to_string_lossy().into_owned();
                                let new_path_str = new_path.to_string_lossy().into_owned();
                                cx_ren.wb.update(|w| {
                                    for tab in &mut w.tabs {
                                        if let TabKind::File {
                                            path: Some(existing),
                                        } = &mut tab.kind
                                            && (*existing == old_path_str
                                                || Path::new(existing.as_str())
                                                    == old_path.as_path())
                                        {
                                            *existing = new_path_str.clone();
                                            tab.title = next_name.clone();
                                        }
                                    }
                                });
                                // Update pinned_main if the renamed file was pinned.
                                let mut updated_pin = None;
                                cx_ren.services.with_mut(|mut s| {
                                    if s.pinned_main.as_deref() == Some(old_path.as_path()) {
                                        s.pinned_main = Some(new_path.clone());
                                        updated_pin = Some(s.relative_display_path(&new_path));
                                    }
                                });
                                if let Some(rel) = updated_pin {
                                    cx_ren.typst_studio.pinned_main.set(Some(rel));
                                }
                                rename_target.set(None);
                                cx_ren.workspace_root_rev.update(|r| *r += 1);
                                let msg = if updated_imports > 0 {
                                    format!(
                                        "Renamed to {next_name} (updated {updated_imports} import file(s) via Tinymist)"
                                    )
                                } else {
                                    format!("Renamed to {next_name}")
                                };
                                cx_ren.toast_status.set(SharedString::from(msg));
                            };
                            view()
                                .test_id("explorer-inline-rename")
                                .w_full()
                                .mt(px(2.0))
                                .p(px(4.0))
                                .rounded(px(6.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().primary)
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    input()
                                        .value(move || rename_input.get())
                                        .on_change(move |v: &str| rename_input.set(v.to_owned()))
                                        .on_submit({
                                            let commit_submit = commit_rename.clone();
                                            move |_: &str| commit_submit()
                                        })
                                        .auto_focus(true)
                                        .flex_1()
                                        .h(px(22.0))
                                        .px(px(6.0))
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                )
                                .child(action_button("Save", ButtonVariant::Primary, commit_rename))
                                .child(action_button("Esc", ButtonVariant::Ghost, move || {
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
                            let del_path = path_for_del_exec.clone();
                            view()
                                .test_id("explorer-inline-delete-confirm")
                                .w_full()
                                .mt(px(2.0))
                                .p(px(4.0))
                                .rounded(px(6.0))
                                .bg(move || theme().background)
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
                                .child(action_button("Yes", ButtonVariant::Primary, move || {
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
                                .child(action_button("No", ButtonVariant::Ghost, move || {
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
                .on_press(move || samples_expanded.update(|v| *v = !*v))
                .cursor(Cursor::Pointer)
                .w_full()
                .px(px(8.0))
                .py(px(5.0))
                .mt(px(4.0))
                .rounded(px(6.0))
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1()
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || {
                        if samples_expanded.get() {
                            "▾ Sample Files & Tools"
                        } else {
                            "▸ Sample Files & Tools"
                        }
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().secondary_foreground),
                ),
        )
        .child(when(
            move || samples_expanded.get(),
            move || {
                view()
                    .flex_col()
                    .gap_1()
                    .pt(px(2.0))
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
                    .child(sidebar_button(
                        "Edit Directory as Buffer (oil.nvim)",
                        ButtonVariant::Secondary,
                        move || dispatch(CommandId::OpenOilDirectory),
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
        .gap_2()
        .child(section_label("ECCLESIA WORKSPACES"))
        .child(view().flex_col().gap_1().child(each(
            move || wb.with(|w| w.workspaces.clone()),
            |ws| ws.id,
            move |ws_sig, _idx| {
                let ws_id: WorkspaceId = ws_sig.get_untracked().id;
                let cx_sw = cx;
                button()
                    .on_press(move || {
                        cx_sw.wb.update(|w| w.switch_workspace(ws_id));
                        sync_active_tab_into_signals(&cx_sw);
                    })
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .justify_start()
                    .gap_2()
                    .border_1()
                    .border_color(move || {
                        if wb.with(|w| w.active_workspace == ws_id) {
                            theme().primary
                        } else {
                            theme().border
                        }
                    })
                    .child(pill_badge(move || ws_sig.get().badge))
                    .child(
                        text(move || ws_sig.get().name)
                            .text_xs()
                            .text_left()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    )
                    .child(view().flex_1())
                    .child(
                        text(move || {
                            let cnt = wb.with(|w| w.workspace_tab_count(ws_id));
                            let sleep = if ws_sig.get().hibernated { " zZ" } else { "" };
                            format!("{cnt}{sleep}")
                        })
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    )
            },
        )))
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
        ))
        .child(section_label("COLORED TAB STACKS & TILING"))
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
        ))
        .child(section_label("RECENTLY CLOSED TRASH"))
        .child(kv_row("Closed Items", move || {
            wb.with(|w| w.closed_trash.len().to_string())
        }))
        .child(sidebar_button(
            "Restore Last Closed Tab / Stack",
            ButtonVariant::Ghost,
            move || dispatch(CommandId::RestoreLastClosed),
        ))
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

    view()
        .flex_col()
        .gap_2()
        .child(sidebar_button(
            "+ New Persistent Buffer Note",
            ButtonVariant::Primary,
            move || dispatch(CommandId::NewBufferNote),
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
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
        .child(
            view()
                .p(px(6.0))
                .rounded(px(6.0))
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .gap(px(2.0))
                .child(
                    text("SCRATCH / HOME DIRECTORY")
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(move || scratch_dir_sig.get())
                        .text_size(px(10.5))
                        .text_color(move || theme().foreground),
                ),
        )
        .child(search_input(
            "FTS5 search buffer notes...",
            note_q,
            move |_| {},
        ))
        .child(section_label("INDESTRUCTIBLE NOTES (SQLITE WAL)"))
        .child(view().flex_col().gap_1().child(each(
            move || {
                let _ = rev.get();
                let q = note_q.get();
                services.with(|s| s.query_notes(&q))
            },
            |n| n.id.clone(),
            move |note_sig, _idx| {
                button()
                    .on_press(move || on_open_note(note_sig.get_untracked()))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .flex_col()
                    .gap_1()
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(move || note_sig.get().title)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(view().flex_1())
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
                        .text_color(move || theme().muted_foreground),
                    )
            },
        )))
        .child(
            text("Auto-saved via CRC32C delta WAL + Zstd blobs. Zero nagging dialogs.")
                .text_xs()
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

    let toggle_pill = |label: &'static str, tip: &'static str, sig: Signal<bool>| {
        button()
            .on_press(move || sig.update(|v| *v = !*v))
            .accessibility_label(tip)
            .tooltip(bar_tooltip(tip))
            .cursor(Cursor::Pointer)
            .selected(move || sig.get())
            .h(px(24.0))
            .px(px(7.0))
            .rounded(px(4.0))
            .items_center()
            .justify_center()
            .border_1()
            .border_color(move || {
                if sig.get() {
                    theme().primary
                } else {
                    theme().border
                }
            })
            .bg(move || {
                if sig.get() {
                    theme().primary
                } else {
                    theme().secondary
                }
            })
            .hover(|s| s.bg(move || theme().accent))
            .child(
                text(label)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || {
                        if sig.get() {
                            theme().primary_foreground
                        } else {
                            theme().secondary_foreground
                        }
                    }),
            )
    };

    view()
        .flex_col()
        .gap_2()
        .child(section_label("SEARCH IN WORKSPACE FILES"))
        .child(search_input(
            "Search across workspace files...",
            find_q,
            move |_| {},
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(toggle_pill("Aa", "Match Case", case_sensitive))
                .child(toggle_pill(".*", "Use Regular Expression", use_regex))
                .child(view().flex_1())
                .child(action_button("In File", ButtonVariant::Ghost, move || {
                    dispatch(CommandId::OpenFindInFile);
                }))
                .child(action_button(
                    "Replace…",
                    ButtonVariant::Secondary,
                    move || {
                        dispatch(CommandId::OpenWorkspaceReplace);
                    },
                )),
        )
        .child(search_input(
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
                    Ok(files) if files.is_empty() => "No matches found in workspace".to_owned(),
                    Ok(files) => {
                        let total_hits: usize = files.iter().map(|f| f.total_matches).sum();
                        format!("{total_hits} match(es) in {} file(s)", files.len())
                    }
                    Err(err) => format!("Regex error: {err}"),
                })
            })
            .text_xs()
            .text_color(move || {
                ws_matches.with(|res| {
                    if res.is_err() {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                })
            }),
        )
        .child(view().flex_col().gap_1().child(each(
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
                button()
                    .on_press(move || {
                        open_file_path_in_explorer(&cx, &open_path, &open_name, dispatch);
                        on_jump_to_line(line_num, 0);
                    })
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .flex_col()
                    .items_start()
                    .gap(px(2.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .child(
                        text(header)
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().primary),
                    )
                    .child(
                        text(excerpt)
                            .text_xs()
                            .text_left()
                            .text_color(move || theme().foreground),
                    )
            },
        )))
        .child(section_label("OFFLINE SPELL CHECK (F7)"))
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
                view().flex_col().gap_1().child(each(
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
                        let mut row = view()
                            .flex_col()
                            .gap_1()
                            .p(px(6.0))
                            .rounded(px(6.0))
                            .bg(move || theme().background)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                button()
                                    .on_press(move || on_jump_to_line(jump_line, jump_col))
                                    .w_full()
                                    .justify_start()
                                    .rounded(px(4.0))
                                    .hover(|s| s.bg(move || theme().accent))
                                    .child(
                                        text(header)
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    ),
                            );
                        let mut actions = view().flex_row().gap_1().items_center();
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
        ))
        // Collapsible Text Tools & Transforms drawer (collapsed by default so Search stays clean!)
        .child(
            button()
                .on_press(move || text_tools_expanded.update(|v| *v = !*v))
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .mt(px(4.0))
                .rounded(px(6.0))
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1()
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || {
                        if text_tools_expanded.get() {
                            "▾ Text Tools & Transforms"
                        } else {
                            "▸ Text Tools & Transforms"
                        }
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().secondary_foreground),
                ),
        )
        .child(when(
            move || text_tools_expanded.get(),
            move || {
                view()
                    .flex_col()
                    .gap_1()
                    .pt(px(2.0))
                    .child(section_label("CONVERT CASE (SELECTION OR BUFFER)"))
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
                    ))
                    .child(section_label("WRITING & LINE OPERATIONS"))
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
                    ))
                    .child(section_label("ENCODE, FORMAT & HEX"))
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
                    .child(kv_row("BLAKE3 Hash", move || {
                        let h = compute_hash(buf.get().as_bytes(), HashAlgo::Blake3);
                        h.chars().take(12).collect::<String>()
                    }))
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
        .gap_2()
        .child(section_label("COMMIT COMPOSER (CONVENTIONAL)"))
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
        )
        .child(section_label("DIFF & HISTORY TOOLS"))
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
        ))
        .child(section_label("CHANGED FILES"))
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
        .child(when(
            move || cx.git_file_badges.with(HashMap::is_empty),
            move || {
                text("Working tree clean (or not a Git repository).")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || {
                let root = services.with(|s| s.workspace_root.clone());
                let mut rows: Vec<(PathBuf, String, GitFileBadge)> = cx.git_file_badges.with(|m| {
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
                button()
                    .on_press(move || {
                        open_file_path_in_explorer(&cx, &open_path, &open_name, dispatch);
                    })
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .child(
                        text(rel_path)
                            .text_xs()
                            .text_left()
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(badge.code()))
            },
        )))
        .child(section_label("GIT REMOTES & FORGES"))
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
        .child(view().flex_col().gap_1().child(each(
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
        .child(kv_row("Active Identity", move || {
            cx.wb
                .with(|w| {
                    w.current_workspace()
                        .and_then(|ws| ws.identity_profile.clone())
                })
                .unwrap_or_else(|| "default".to_owned())
        }))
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
        .gap_2()
        .child(section_label("DOCUMENT OUTLINE"))
        .child(when(
            move || extract_outline(&buf_sig.get(), lang_sig.get().as_str()).is_empty(),
            move || {
                text("No headings or symbols found in this file.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || extract_outline(&buf_sig.get(), lang_sig.get().as_str()),
            |sym| format!("{}:{}:{:?}", sym.start_line, sym.name, sym.kind),
            move |sym_sig, _idx| {
                let sym = sym_sig.get_untracked();
                let line_1 = u32::try_from(sym.start_line.saturating_add(1)).unwrap_or(1);
                let kind_tag = short_symbol_kind_badge(sym.kind);
                button()
                    .on_press(move || on_jump_to_line(line_1, 0))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(move || theme().accent))
                    .child(pill_badge(kind_tag))
                    .child(
                        text(sym.name)
                            .text_xs()
                            .text_left()
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(
                        text(format!("L{line_1}"))
                            .text_size(px(10.5))
                            .text_color(move || theme().muted_foreground),
                    )
            },
        )))
        .child(section_label("SYNTAX-AWARE PROSE ANALYTICS"))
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
        .child(kv_row("500-Word Goal", move || {
            prose
                .get()
                .goal_percent
                .map_or_else(|| "0%".to_owned(), |p| format!("{p:.1}%"))
        }))
        .child(section_label("SYNTAX STRUCTURE & FOLDS"))
        .child(kv_row("Foldable Regions", move || {
            compute_fold_ranges(&buf_sig.get(), lang_sig.get().as_str())
                .len()
                .to_string()
        }))
        .child(kv_row("Rainbow Brackets", move || {
            let brackets = find_rainbow_brackets(&buf_sig.get());
            let errors = brackets.iter().filter(|b| b.depth.is_none()).count();
            format!("{} total | {} unmatched", brackets.len(), errors)
        }))
}

fn lsp_dap_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let services = cx.services;
    let lang_sig = cx.active_lang;
    let cursor_line = cx.current_cursor_line;
    let bp_rev = signal(0_u64);

    view()
        .flex_col()
        .gap_2()
        .child(section_label("PROBLEMS & DIAGNOSTICS"))
        .child(sidebar_button(
            "Open Problems & TODOs Drawer (Ctrl+Alt+T)",
            ButtonVariant::Primary,
            move || dispatch(CommandId::ToggleTroubleDrawer),
        ))
        .child(
            view()
                .flex_row()
                .gap_1()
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
        )
        .child(section_label("LSP 3.18 & :MASON TOOLCHAINS"))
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
            let plan = services.with(|s| s.formatters.plan_for_document(lang.as_str(), &[], None));
            if plan.is_empty() {
                "None configured".to_owned()
            } else {
                plan.into_iter()
                    .map(|p| p.step.tool_id)
                    .collect::<Vec<_>>()
                    .join(" -> ")
            }
        }))
        .child(section_label("DAP DEBUGGER & BREAKPOINTS"))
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
        ))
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
        .gap_2()
        .child(section_label("3-TIER INPUT MODE (VS CODE DEFAULT)"))
        .child(sidebar_button(
            move || {
                let mode = match profile.get() {
                    InputProfile::StandardVsCode => "VS Code",
                    InputProfile::VimLazyVim => "Vim / LazyVim",
                    InputProfile::Hybrid => "Hybrid",
                };
                format!("Active Mode: {mode}")
            },
            ButtonVariant::Primary,
            move || dispatch(CommandId::CycleInputProfile),
        ))
        .child(section_label("SCRATCH / HOME STORAGE"))
        .child(
            text(move || cx.scratch_home_dir.get())
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(sidebar_button(
            "Set Scratch / Home Folder...",
            ButtonVariant::Secondary,
            move || dispatch(CommandId::ChooseScratchHomeFolder),
        ))
        .child(section_label("COMMAND CHAINS"))
        .child(sidebar_button(
            "Run: Typst Studio Focus",
            ButtonVariant::Secondary,
            move || dispatch(CommandId::RunChainTypstFocus),
        ))
        .child(sidebar_button(
            "Run: Air-Gapped Deep Work",
            ButtonVariant::Ghost,
            move || dispatch(CommandId::RunChainAirGapped),
        ))
        .child(section_label("SAVED SESSIONS"))
        .child(sidebar_button(
            "Save Session Snapshot",
            ButtonVariant::Secondary,
            move || dispatch(CommandId::SaveSessionSnapshot),
        ))
        .child(kv_row("Saved Snapshots", move || {
            wb.with(|w| w.saved_sessions.len().to_string())
        }))
        .child(section_label("SECURITY, REMOTE & AI SLOT"))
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
        }))
}

fn terminal_network_panel(
    cx: PanelContext,
    dispatch: impl Fn(CommandId) + Copy + 'static,
) -> impl IntoElement {
    let services = cx.services;
    let offline = cx.offline_mode;

    view()
        .flex_col()
        .gap_2()
        .child(section_label("INTEGRATED TERMINAL (VT100 + OSC 133)"))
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
        }))
        .child(section_label("NETGATE PRIVACY & NETWORK INSPECTOR"))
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
        }))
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
}
