//! Interactive drawers for all 10 built-in Vivaldi-inspired Side Panels wired to real backend crates.

use std::collections::HashSet;
use std::path::PathBuf;

use ecclesia_modal::InputProfile;
use ecclesia_search::{
    HashAlgo, SearchMode, SearchOptions, SpellIssue, compute_hash, find_matches,
};
use ecclesia_syntax::{
    WordGoal, analyze_prose, compute_fold_ranges, extract_outline, find_rainbow_brackets,
};
use ecclesia_text::Rope;
use ecclesia_ui::controls::{
    ButtonVariant, action_button, pill_badge, search_input, sidebar_button,
};
use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::commands::CommandId;
use crate::services::{FolderTreeRow, NoteSummaryItem, ServiceHandle};
use crate::typst_studio::{TypstExportAction, TypstStudioContext, typst_studio_view};
use crate::workbench::{
    PanelBehavior, SidePanel, StackColor, TabId, TabKind, TileLayout, WorkbenchState, WorkspaceId,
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
    pub typst_studio: TypstStudioContext,
}

/// Renders the currently active Side Panel drawer (`SidePanel::Explorer` .. `SidePanel::Terminal`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn side_panel_drawer(
    cx: PanelContext,
    width_px: f32,
    dispatch: impl Fn(CommandId) + Copy + 'static,
    on_apply_buffer: impl Fn(String, &'static str) + Copy + 'static,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_fix_spelling: impl Fn(SpellIssue, String) + Copy + 'static,
    on_add_dict_word: impl Fn(String) + Copy + 'static,
    on_typst_export: impl Fn(TypstExportAction) + Copy + 'static,
    on_refresh_fonts: impl Fn() + Copy + 'static,
    on_open_note: impl Fn(NoteSummaryItem) + Copy + 'static,
) -> impl IntoElement {
    let cx_body = cx;
    let is_floating = move || cx.wb.with(|w| w.panel_behavior == PanelBehavior::Floating);

    view()
        .w(px(width_px))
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
                .child(action_button(
                    move || {
                        if cx.wb.with(|w| w.panel_behavior == PanelBehavior::Floating) {
                            "Float"
                        } else {
                            "Dock"
                        }
                    },
                    ButtonVariant::Ghost,
                    move || dispatch(CommandId::TogglePanelFloating),
                )),
        )
        // Scrollable Drawer Body
        .child(
            scroll().flex_1().child(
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
                                search_tools_panel(cx, dispatch, on_fix_spelling, on_add_dict_word)
                            }
                        },
                    ))
                    .child(when(
                        move || cx_body.active_panel.get() == Some(SidePanel::SourceControl),
                        {
                            let cx = cx_body;
                            move || source_control_panel(cx)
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
                                )
                            }
                        },
                    ))
                    .child(when(
                        move || cx_body.active_panel.get() == Some(SidePanel::Outline),
                        {
                            let cx = cx_body;
                            move || outline_prose_panel(cx)
                        },
                    ))
                    .child(when(
                        move || cx_body.active_panel.get() == Some(SidePanel::Diagnostics),
                        {
                            let cx = cx_body;
                            move || lsp_dap_panel(cx)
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
    view()
        .flex_col()
        .gap_2()
        .child(
            view().flex_row().items_center().gap_1().child(
                text(move || {
                    let _rev = cx_header.workspace_root_rev.get();
                    let name = cx_header.services.with(|s| s.workspace_folder_name());
                    format!("WORKSPACE: {}", name.to_uppercase())
                })
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground)
                .min_w(px(0.0))
                .flex_shrink(1.0),
            ),
        )
        .child(sidebar_button(
            "Open Folder... (Ctrl+K O)",
            ButtonVariant::Secondary,
            move || dispatch(CommandId::OpenFolderFromDisk),
        ))
        .child(view().flex_col().gap_1().child(each(
            move || {
                let _rev = cx_tree.workspace_root_rev.get();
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
                let name_for_click = row.name.clone();
                let is_dir = row.is_dir;
                let cx_open = cx;
                button()
                    .on_press(move || {
                        if is_dir {
                            let target = path_for_click.clone();
                            cx_open.expanded_dirs.update(|exp| {
                                if !exp.remove(&target) {
                                    exp.insert(target);
                                }
                            });
                        } else {
                            let path_str = path_for_click.display().to_string();
                            let existing = cx_open.wb.with(|w| {
                                w.tabs.iter().find_map(|t| match &t.kind {
                                    TabKind::File { path: Some(p) } if *p == path_str => Some(t.id),
                                    _ => None,
                                })
                            });
                            cx_open.home_open.set(false);
                            cx_open.hex_mode.set(false);
                            if let Some(tid) = existing {
                                activate_tab_in_context(&cx_open, tid);
                            } else if let Ok(bytes) = std::fs::read(&path_for_click) {
                                let decoded = ecclesia_text::decode_bytes(&bytes);
                                let content = decoded.text;
                                let lang = ecclesia_editor::detect_language(
                                    Some(name_for_click.as_str()),
                                    &content,
                                )
                                .unwrap_or("text")
                                .to_owned();
                                let is_typst = crate::preview_tabs::is_typst_document(
                                    &lang,
                                    name_for_click.as_str(),
                                );
                                let is_md = crate::preview_tabs::is_markdown_document(
                                    &lang,
                                    name_for_click.as_str(),
                                    false,
                                );
                                flush_live_buffer_to_workbench(&cx_open);
                                cx_open.wb.update(|w| {
                                    w.open_tab(
                                        name_for_click.clone(),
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
                                sync_active_tab_into_signals(&cx_open);
                                if is_typst
                                    || (is_md
                                        && cx_open
                                            .services
                                            .with(|s| s.user_settings.markdown_auto_preview))
                                {
                                    dispatch(CommandId::OpenPreviewToSide);
                                }
                                cx_open
                                    .toast_status
                                    .set(SharedString::from(format!("Opened {name_for_click}")));
                            }
                        }
                    })
                    .w_full()
                    .pl(px(indent_px))
                    .pr(px(8.0))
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
                            .text_color(move || theme().foreground),
                    )
            },
        )))
        .child(section_label("QUICK SAMPLES"))
        .child(sidebar_button(
            "main.rs (Rust)",
            ButtonVariant::Ghost,
            move || {
                dispatch(CommandId::OpenRustSample);
            },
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
        .child(kv_row(
            "Bundled Highlighters",
            format!(
                "{} Pygments",
                ecclesia_editor::bundled_pygments_lexer_count()
            ),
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
            move || format!("Stack Mode: {:?}", wb.with(|w| w.stack_display_mode)),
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

    view()
        .flex_col()
        .gap_2()
        .child(sidebar_button(
            "+ New Persistent Buffer Note",
            ButtonVariant::Primary,
            move || dispatch(CommandId::NewBufferNote),
        ))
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
) -> impl IntoElement {
    let find_q = cx.find_query;
    let buf = cx.buffer_text;
    let services = cx.services;
    let spell_enabled = cx.spell_check_enabled;
    let spell_rev = cx.spell_rev;

    view()
        .flex_col()
        .gap_2()
        .child(section_label("FIND IN ACTIVE BUFFER"))
        .child(search_input("Search text or regex...", find_q, move |_| {}))
        .child(kv_row("Matches", move || {
            let q = find_q.get();
            if q.is_empty() {
                return "0".to_owned();
            }
            let text_now = buf.get();
            find_matches(&text_now, &q, SearchOptions::default()).map_or_else(
                |_| "Invalid regex".to_owned(),
                |m| format!("{} hit(s)", m.len()),
            )
        }))
        .child(kv_row("Regex Mode", move || {
            let q = find_q.get();
            if q.is_empty() {
                return "Ready".to_owned();
            }
            let opts = SearchOptions {
                mode: SearchMode::Regex,
                ..Default::default()
            };
            find_matches(&buf.get(), &q, opts).map_or_else(
                |_| "Pattern error".to_owned(),
                |m| format!("{} regex hit(s)", m.len()),
            )
        }))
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
                        if txt.len() > 250_000 {
                            return Vec::new();
                        }
                        services.with(|s| s.spell_checker.check_text(&txt, 16))
                    },
                    |iss| format!("{}:{}:{}", iss.line, iss.start_col, iss.word),
                    move |iss_sig, _idx| {
                        let iss = iss_sig.get_untracked();
                        let top_suggestion = iss.suggestions.first().cloned();
                        let word_for_add = iss.word.clone();
                        let header = format!("L{}: \"{}\"", iss.line + 1, iss.word);
                        let mut row = view()
                            .flex_col()
                            .gap_1()
                            .p(px(6.0))
                            .rounded(px(6.0))
                            .bg(move || theme().background)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                text(header)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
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
}

fn source_control_panel(cx: PanelContext) -> impl IntoElement {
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
        .child(section_label("LOCAL GIT & COMMIT GRAPH"))
        .child(kv_row("Gutter Hunks", move || {
            let cur = buf.get();
            format!(
                "{} hunk(s) vs empty",
                services.with(|s| s.count_diff_hunks("", &cur))
            )
        }))
        .child(kv_row("Commit Graph", move || {
            services.with(|s| s.sample_graph_lane_summary())
        }))
        .child(section_label("MULTI-FORGE & IDENTITY GUARD"))
        .child(view().flex_col().gap_1().child(each(
            move || {
                let _ = offline.get();
                services.with(|s| s.forge_status_lines())
            },
            |row| row.0.clone(),
            move |row_sig, _idx| {
                kv_row("Forge", move || {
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

fn outline_prose_panel(cx: PanelContext) -> impl IntoElement {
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
            format!("{} total · {} unmatched", brackets.len(), errors)
        }))
        .child(section_label("DOCUMENT OUTLINE"))
        .child(view().flex_col().gap_1().child(each(
            move || extract_outline(&buf_sig.get(), lang_sig.get().as_str()),
            |sym| format!("{}:{}", sym.start_line, sym.name),
            move |sym_sig, _idx| {
                kv_row("L", move || {
                    let s = sym_sig.get();
                    format!("{}  ({:?} · L{})", s.name, s.kind, s.start_line + 1)
                })
            },
        )))
}

fn lsp_dap_panel(cx: PanelContext) -> impl IntoElement {
    let services = cx.services;
    let lang_sig = cx.active_lang;
    let bp_rev = signal(0_u64);

    view()
        .flex_col()
        .gap_2()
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
            "Toggle Line 1 Breakpoint",
            ButtonVariant::Secondary,
            move || {
                services.with_mut(|mut s| {
                    s.breakpoints.toggle_line("active_buffer", 1);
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
            move || format!("Active Mode: {:?}", profile.get()),
            ButtonVariant::Primary,
            move || dispatch(CommandId::CycleInputProfile),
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
            format!(
                "{} configured (SSH/WSL2)",
                services.with(|s| s.remote_targets.len())
            )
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
