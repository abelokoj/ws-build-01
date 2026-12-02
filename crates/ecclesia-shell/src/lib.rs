//! Ecclesia Editor chrome shell — Vivaldi-inspired UI built natively on NSH,
//! wiring all 18 core Rust engines (Text/Rope/PieceTree/MultiBuffer, 597 Pygments lexers,
//! Syntax/Prose analytics, Buffer Notes SQLite WAL+FTS5, Notepad++ Search/Transforms/Hex,
//! Vim/LazyVim 3-Tier Modal FSM, Git/Multi-Forge, Typst/Tinymist Studio, LSP 3.18/:Mason,
//! DAP Debugger, Integrated Terminal, Remote Dev, Workspace Trust/Vault, Extensions/Emmet).

pub mod clipboard_img;
pub mod commands;
mod context_menu;
pub mod file_drop;
pub mod markdown;
pub mod panels;
pub mod preview_tabs;
pub mod services;
pub mod settings;
mod settings_ui;
mod shortcuts;
pub mod smooth_motion;
pub mod start_page;
pub mod typst_assist;
pub mod typst_modals;
pub mod typst_preview;
pub mod typst_studio;
pub mod workbench;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clipboard_img::{
    decode_clipboard_image_data_uri, read_clipboard_image_png, save_clipboard_png_to_assets,
};
use commands::{CommandId, eval_quick_input, filter_commands, parse_go_to_line_query};
use context_menu::{ContextMenuAction, EditorContextMenuState, editor_context_menu_view};
use ecclesia_editor::{
    DocumentMetrics, ensure_pygments_highlighter, register_all_pygments_languages,
};
use ecclesia_ext::{SnippetContext, SnippetSession, expand_snippet};
use ecclesia_modal::InputProfile;
use ecclesia_net::NetworkMode;
use ecclesia_search::{
    Base64Variant, BytesPerRow, CaseKind, DuplicateMode, EmptyMode, HashAlgo, SortKind, SortOrder,
    SpellChecker, SpellIssue, TrimSide, WordSpanAtCursor, base64_decode, base64_encode,
    collapse_whitespace, compute_hash, compute_text_stats, format_hex_dump, format_json,
    html_escape, html_unescape, join_lines, minify_json, number_lines, remove_duplicate_lines,
    remove_empty_lines, reverse_lines, slugify, smart_quotes, smart_title_case, sort_lines,
    split_lines_at_width, straighten_quotes, toggle_bullet_lines, toggle_quote_lines,
    transform_case, trim_whitespace, url_decode, url_encode,
};
use ecclesia_syntax::{analyze_prose, compute_breadcrumbs, extract_outline};
use ecclesia_text::{Rope, decode_bytes};
use ecclesia_typst::{
    DocumentSnapshot, EditPlan, EditPosition, EditRange, ExportOptions, InProcessJump,
    InlineFormatKind, LspCodeAction, LspFoldingRange, LspHoverInfo, LspInlayHint, LspSemanticToken,
    MathConcealConfig, MathConcealMode, MathSpanStyle, OwnedTypstSnippet, ReviewComment,
    TypstCursorContext, adjust_heading_level, apply_lsp_text_edits, complete_typst_prefix,
    compute_math_conceals, cycle_typst_list, detect_typst_context, extract_identifier_at_end,
    extract_snippet_trigger_at_cursor, extract_typst_color_swatches, extract_typst_labels,
    extract_typst_pdf_text_layers, filter_conceals_for_active_lines, find_exact_typst_snippet,
    handle_smart_backspace, handle_smart_ctrl_enter, handle_smart_enter, handle_smart_tab,
    lookup_typst_doc, match_typst_snippets, renumber_ordered_lists, search_symbols,
    toggle_inline_wrap, wrap_inline_math,
};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, keycap, pill_badge, rail_icon_button, search_input_with_focus,
    status_pill,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::{
    DEFAULT_CODE_FONT_STACK, DEFAULT_MATH_FONT_STACK, Density, FAMILIES, ThemeChoice,
    apply as apply_theme,
};
use file_drop::{
    DroppedFileKind, MAX_DROPPED_FILE_BYTES, classify_dropped_file, format_typst_dropped_asset,
    format_url_paste_over_selection, parse_file_uri,
};
use markdown::{MARKDOWN_SAMPLE, MarkdownViewMode, markdown_preview_pane, toggle_markdown_task};
use nsh_base::editor::{
    EditorBlock, EditorCodeActionRequest, EditorCompletionItem, EditorCompletionKind,
    EditorCompletionRequest, EditorDecoration, EditorDefinitionRequest, EditorDefinitionTrigger,
    EditorEdit, EditorEvent, EditorFoldRange, EditorGutterMark, EditorHoverEvent,
    EditorTextPressEvent, EditorToken,
};
use nsh_base::{
    Editor, EditorApi, EditorCommand, EditorContextMenuEvent, EditorDiagnostic,
    EditorDiagnosticSeverity, EditorPosition, EditorRange, EditorSelection, button, editor, theme,
    title_bar,
};
use nsh_core::element::desktop::window as desktop_window;
use nsh_core::platform::Appearance;
use nsh_core::prelude::*;
use panels::{
    PanelContext, activate_tab_in_context, flush_live_buffer_to_workbench, next_workspace_color,
    side_panel_drawer, sync_active_tab_into_signals,
};
use preview_tabs::{
    PreviewAreaState, PreviewKind, detect_preview_kind, is_markdown_document, is_typst_document,
    preview_tab_bar_view,
};
use services::{NoteSummaryItem, ServiceHandle, ShellServices};
use settings_ui::{TypstExperienceSettings, settings_modal_with_experience};
use smooth_motion::{SmoothScrollState, SmoothZoomState, compute_anchored_scroll_y};
use start_page::start_page_view;
use typst_assist::{TypstAssistState, typst_assist_popup};
use typst_modals::{
    AssetPreviewInfo, CodeActionsState, ColorPickerState, CommentComposerState, ExportModalState,
    HoverPeriscopeState, MatrixModalState, ReferenceItem, ReferencesPopoverState,
    RenameSymbolState, SignatureHelpState, asset_preview_pane, code_actions_popover,
    color_picker_popover_view, export_modal_view, hover_periscope_card, is_previewable_asset_path,
    matrix_modal_view, references_popover_view, rename_symbol_modal_view,
    review_comment_composer_modal, signature_help_tooltip_view,
};
use typst_preview::{
    PresentationState, PreviewJumpFlash, PreviewLayoutSplit, PreviewSearchState,
    PreviewSelectionState, TypstLiveState, TypstPreviewSignals, compute_fit_page_zoom,
    compute_fit_width_zoom, compute_page_scroll_y_f32, typst_bottom_status_strip,
    typst_live_preview_pane, typst_popout_window_view, typst_presentation_overlay,
    typst_speaker_window_view, typst_top_toolbar_controls,
};
use typst_studio::{TypstExportAction, TypstStudioAction, TypstStudioContext, TypstStudioTab};
use workbench::{
    PanelBehavior, SidePanel, StackDisplayMode, TabKind, TabVisualStyle, TileLayout,
    WorkbenchState, WorkspaceId,
};

const RUST_SAMPLE: &str = r#"//! Ecclesia Editor — Blazingly Fast Native Rust + NSH Editor

fn main() {
    let lexers = 597;
    println!("Hello from Ecclesia Editor ({lexers} Pygments languages built in)!");
}
"#;

const TYPST_SAMPLE: &str = r#"#set page(paper: "a4", margin: 2cm)
#set text(font: "New Computer Modern", size: 11pt)

= Ecclesia Editor: Native Typst Studio <intro>

Ecclesia embeds *Typst* and *Tinymist* natively with zero browser overhead.

== Mathematical Typesetting <math>

$ integral_0^infinity e^(-x^2) dif x = sqrt(pi) / 2 $
"#;

const PYTHON_SAMPLE: &str = r#"#!/usr/bin/env python3
"""Quick sample showing live Pygments highlighting & O(log N) word count."""

def fibonacci(n: int) -> list[int]:
    seq = [0, 1]
    for _ in range(max(0, n - 2)):
        seq.append(seq[-1] + seq[-2])
    return seq[:n]

print(fibonacci(10))
"#;

/// Startup configuration passed from `ecclesia-app` / `ecclesia-cli` into the shell.
#[derive(Debug, Clone, Default)]
pub struct ShellLaunchConfig {
    /// Initial workspace root directory (defaults to current directory).
    pub workspace_root: Option<PathBuf>,
    /// Start immediately in Air-Gapped Offline Mode (`--offline`).
    pub start_offline: bool,
    /// Open directly to a newly created persistent Buffer Note (`--note`).
    pub start_in_note: bool,
    /// Optional title for `--note <title>`.
    pub note_title: Option<String>,
    /// Files passed on the command line to open immediately on startup.
    pub initial_files: Vec<PathBuf>,
    /// Start directly in the Hex Inspector view (`--hex`).
    pub start_hex: bool,
}

/// Renders the complete frameless Vivaldi-inspired NSH shell with default launch config.
pub fn root_shell() -> impl IntoElement {
    root_shell_with_config(ShellLaunchConfig::default())
}

/// Renders the complete frameless Vivaldi-inspired NSH shell with explicit startup options.
pub fn root_shell_with_config(config: ShellLaunchConfig) -> impl IntoElement {
    register_all_pygments_languages();
    shortcuts::register_typst_editor_language();

    let workspace_root = config
        .workspace_root
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let services = ServiceHandle::new(ShellServices::initialize(
        workspace_root,
        config.start_offline,
    ));

    let initial_wb = WorkbenchState::starter(RUST_SAMPLE, TYPST_SAMPLE, PYTHON_SAMPLE);
    let initial_active_id = initial_wb.active_tab().map(|t| t.id);
    let wb = signal(initial_wb);
    let active_tab_id = signal(initial_active_id);
    let editor_ref = component_ref::<Editor>();

    let offline_mode = signal(config.start_offline);
    let workspace_trusted = signal(services.with(|s| s.is_workspace_trusted()));
    let active_panel = signal(Some(SidePanel::Explorer));
    let last_active_panel = signal(SidePanel::Explorer);
    let workspace_root_rev = signal(0_u64);
    let expanded_dirs = signal(HashSet::<PathBuf>::new());
    let file_drag_active = signal(false);
    let initial_dark_mode = services.with(|s| s.user_settings.dark_mode);
    let initial_family_idx = services.with(|s| {
        FAMILIES
            .iter()
            .position(|f| f.id == s.user_settings.theme_family_id)
            .unwrap_or(0)
    });
    let dark_mode = signal(initial_dark_mode);
    let family_idx = signal(initial_family_idx);
    let quick_open = signal(false);
    let quick_query = signal(String::new());
    let go_to_line_open = signal(false);
    let go_to_line_query = signal(String::new());
    let context_menu = signal(EditorContextMenuState::default());
    let word_wrap = signal(services.with(|s| s.user_settings.word_wrap));
    let spell_check_enabled = signal(services.with(|s| s.user_settings.spell_check_enabled));
    let show_whitespaces = signal(services.with(|s| s.user_settings.show_whitespaces));
    let show_line_numbers = signal(services.with(|s| s.user_settings.show_line_numbers));
    let spell_rev = signal(0_u64);
    let selected_text_sig = signal(String::new());
    let diag_cursor_idx = signal(0_usize);
    let spell_cursor_idx = signal(0_usize);
    let nav_back = signal(Vec::<workbench::TabId>::new());
    let nav_forward = signal(Vec::<workbench::TabId>::new());
    let ws_popover_open = signal(false);
    let summary_open = signal(false);
    let break_mode = signal(false);
    let home_open = signal(false);
    let terminal_open = signal(false);
    let hex_mode = signal(config.start_hex);
    let settings_open = signal(false);
    let md_mode = signal(MarkdownViewMode::Split);
    let preview_area = signal(PreviewAreaState::default());
    let preview_selection = signal(PreviewSelectionState::default());
    let preview_scroll_ref = element_ref();
    let suppress_editor_sync = signal(false);
    let text_layer_loading_tabs = signal(HashSet::<u64>::new());
    let editor_focus_rev = signal(0_u64);
    let editor_focused = signal(false);
    let editor_completion_open = signal(false);
    let editor_font_size = signal(13.0_f32);
    let typst_zoom = signal(100_u32);
    let typst_zoom_f32 = signal(100.0_f32);
    let smooth_scrolling = signal(services.with(|s| s.user_settings.typst_smooth_scrolling));
    let smooth_scroll = signal(SmoothScrollState::new());
    let smooth_scroll_pumping = signal(false);
    let smooth_zoom = signal(SmoothZoomState::new());
    let smooth_zoom_pumping = signal(false);
    let editor_scroll_x = signal(0.0_f32);
    let editor_scroll_max_y = signal(0.0_f32);
    let editor_viewport_h = signal(640.0_f32);

    let math_conceal_enabled =
        signal(services.with(|s| s.user_settings.typst_math_conceal_enabled));
    let math_conceal_mode =
        signal(services.with(|s| s.user_settings.typst_math_conceal_mode.clone()));
    let auto_renumber_lists = signal(services.with(|s| s.user_settings.typst_auto_renumber_lists));
    let hover_periscope = signal(services.with(|s| s.user_settings.typst_hover_periscope));
    let preserve_images_in_dark =
        signal(services.with(|s| s.user_settings.typst_preserve_images_in_dark));
    let prose_shortcuts = signal(services.with(|s| s.user_settings.typst_prose_shortcuts));
    let auto_expand_math_snippets =
        signal(services.with(|s| s.user_settings.typst_auto_expand_math_snippets));

    let snippet_session = signal(Option::<SnippetSession>::None);
    let current_cursor_line = signal(1_u32);
    let active_caret_lines = signal(vec![0_u32]);

    let typst_preview_dark = signal(services.with(|s| s.user_settings.typst_preview_dark_mode));
    let typst_icon_size_px = signal(services.with(|s| s.user_settings.clamped_typst_icon_size()));
    let typst_slide_mode = signal(false);
    let typst_pinned_main = signal(None::<String>);
    let typst_watch_rev = signal(0_u64);
    let typst_path_input = signal(services.with(|s| s.user_settings.typst_binary_path.clone()));
    let tinymist_path_input =
        signal(services.with(|s| s.user_settings.tinymist_binary_path.clone()));
    let typst_live = signal(services.with(|s| {
        let tinymist_pid = s
            .tinymist_lsp
            .as_ref()
            .and_then(|lsp| lsp.is_running().then(|| lsp.pid()));
        TypstLiveState {
            detected_typst: s.detected_typst.clone(),
            detected_tinymist: s.detected_tinymist.clone(),
            tinymist_pid,
            ..Default::default()
        }
    }));
    let typst_sym_category = signal(SharedString::from("All"));
    let typst_recent_symbols = signal(Vec::<String>::new());
    let typst_studio_tab = signal(TypstStudioTab::Symbols);
    let typst_docs_query = signal(String::new());
    let typst_fonts_query = signal(String::new());
    let typst_available_fonts = signal(Vec::<String>::new());
    let typst_project_fonts = signal(Vec::<String>::new());
    let typst_bib_entries = signal(services.with(|s| s.collect_workspace_bib_entries()));
    let typst_packages = signal(Vec::<(String, String, Vec<String>)>::new());
    let active_review_comments = signal(Vec::<ReviewComment>::new());
    let active_snapshots = signal(Vec::<DocumentSnapshot>::new());
    let rename_symbol_modal = signal(RenameSymbolState::default());
    let references_popover = signal(ReferencesPopoverState::default());
    let signature_help_state = signal(SignatureHelpState::default());
    let color_picker_state = signal(ColorPickerState::default());
    let lsp_inlay_hints = signal(Vec::<LspInlayHint>::new());
    let lsp_semantic_tokens = signal(Vec::<LspSemanticToken>::new());
    let lsp_folding_ranges = signal(Vec::<LspFoldingRange>::new());
    let lsp_decor_seq = signal(0_u64);
    let inproc_compile_seq = signal(0_u64);

    let preview_jump_flash = signal(Option::<PreviewJumpFlash>::None);
    let preview_jump_seq = signal(0_u64);
    let preview_search = signal(PreviewSearchState::default());
    let preview_layout_split = signal(PreviewLayoutSplit::Split);
    let preview_goto_page_input = signal(String::new());
    let preview_current_page = signal(0_usize);
    let preview_viewport_size = signal((640.0_f32, 720.0_f32));
    let preview_popout_open = signal(false);
    let presentation_state = signal(PresentationState::default());

    let export_modal = signal(ExportModalState::default());
    let matrix_modal = signal(MatrixModalState::default());
    let hover_card = signal(HoverPeriscopeState::default());
    let code_actions_state = signal(CodeActionsState::default());
    let comment_composer = signal(CommentComposerState::default());
    let active_asset_preview = signal(Option::<AssetPreviewInfo>::None);

    let typst_assist = signal(TypstAssistState::default());
    let chord_pending = signal(false);

    let input_profile = signal(InputProfile::StandardVsCode);
    let toast_status = signal(SharedString::from("Ready"));

    let note_search_query = signal(String::new());
    let notes_revision = signal(0_u64);
    let find_query = signal(String::new());
    let typst_sym_query = signal(String::new());
    let commit_msg = signal(String::new());

    let active_lang = signal(SharedString::from("rust"));
    let buffer_text = signal(RUST_SAMPLE.to_owned());
    let rope_state = signal(Rope::from_text(RUST_SAMPLE));
    let metrics = Density::Regular.metrics();

    if !config.initial_files.is_empty() {
        for file_path in &config.initial_files {
            if let Ok(raw) = std::fs::read(file_path) {
                let decoded = decode_bytes(&raw).text;
                let title = file_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let lang = ecclesia_editor::detect_language(Some(&title), &decoded)
                    .unwrap_or("text")
                    .to_owned();
                ensure_pygments_highlighter(&lang);
                let is_typst = lang == "typst";
                wb.update(|w| {
                    w.open_tab(
                        title,
                        lang.clone(),
                        decoded.clone(),
                        TabKind::File {
                            path: Some(file_path.to_string_lossy().into_owned()),
                        },
                        is_typst,
                    );
                });
                active_tab_id.set(wb.with_untracked(|w| w.active_tab().map(|t| t.id)));
                active_lang.set(SharedString::from(lang));
                buffer_text.set(decoded.clone());
                rope_state.set(Rope::from_text(&decoded));
            }
        }
    } else if config.start_in_note {
        let title = config
            .note_title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or("CLI Quick Note");
        let initial_body = format!("# {title}\n\n");
        if let Some(note) =
            services.with_mut(|mut s| s.create_persistent_note(title, &initial_body))
        {
            wb.update(|w| {
                w.open_tab(
                    note.title.clone(),
                    "markdown",
                    note.content.clone(),
                    TabKind::BufferNote {
                        note_id: note.id.clone(),
                        global: true,
                    },
                    false,
                );
            });
            active_tab_id.set(wb.with_untracked(|w| w.active_tab().map(|t| t.id)));
            active_lang.set(SharedString::from("markdown"));
            buffer_text.set(note.content.clone());
            rope_state.set(Rope::from_text(&note.content));
        }
    }

    let doc_metrics = computed(move || rope_state.with(|r| DocumentMetrics::from_rope(r, None)));
    let prose_metrics = computed(move || {
        let lang = active_lang.get();
        rope_state.with(|r| analyze_prose(r, lang.as_str(), None))
    });
    let doc_text_stats = computed(move || buffer_text.with(|txt| compute_text_stats(txt)));
    let selection_stats = computed(move || selected_text_sig.with(|sel| compute_text_stats(sel)));
    // Reactive Markdown source for whichever Markdown tab is active in the right-side Preview Area.
    let preview_md_source = computed(move || {
        let target_id = preview_area.with(|p| p.active_source_id);
        let active_id = active_tab_id.get();
        if target_id == active_id {
            buffer_text.get()
        } else if let Some(tid) = target_id {
            wb.with(|w| {
                w.tabs
                    .iter()
                    .find(|t| t.id == tid)
                    .map_or_else(String::new, |t| t.content.clone())
            })
        } else {
            String::new()
        }
    });
    let preview_md_prose = computed(move || {
        let src = preview_md_source.get();
        let r = Rope::from_text(&src);
        analyze_prose(&r, "markdown", None)
    });
    let live_spell_issues = computed(move || {
        let _ = spell_rev.get();
        if !spell_check_enabled.get() {
            return Vec::<SpellIssue>::new();
        }
        buffer_text.with(|txt| {
            if txt.len() > 250_000 {
                return Vec::new();
            }
            services.with(|s| s.spell_checker.check_text(txt, 120))
        })
    });

    let typst_studio_cx = TypstStudioContext {
        buffer_text,
        sym_query: typst_sym_query,
        sym_category: typst_sym_category,
        recent_symbols: typst_recent_symbols,
        studio_tab: typst_studio_tab,
        docs_query: typst_docs_query,
        fonts_query: typst_fonts_query,
        available_fonts: typst_available_fonts,
        pinned_main: typst_pinned_main,
        preview_dark: typst_preview_dark,
        slide_mode: typst_slide_mode,
        icon_size_px: typst_icon_size_px,
        live_state: typst_live,
        project_fonts: typst_project_fonts,
        current_cursor_line,
        bib_entries: typst_bib_entries,
        packages: typst_packages,
        review_comments: active_review_comments,
        snapshots: active_snapshots,
    };

    let panel_cx = PanelContext {
        wb,
        active_tab_id,
        services,
        active_panel,
        workspace_root_rev,
        expanded_dirs,
        toast_status,
        note_search_query,
        notes_revision,
        find_query,
        commit_msg,
        input_profile,
        offline_mode,
        workspace_trusted,
        terminal_open,
        home_open,
        hex_mode,
        buffer_text,
        active_lang,
        rope_state,
        spell_check_enabled,
        spell_rev,
        active_asset_preview,
        typst_studio: typst_studio_cx,
    };

    let typst_experience = TypstExperienceSettings {
        smooth_scrolling,
        math_conceal_enabled,
        math_conceal_mode,
        auto_renumber_lists,
        hover_periscope,
        preserve_images_in_dark,
        prose_shortcuts,
        auto_expand_math_snippets,
    };

    let active_file_key = move || -> String {
        wb.with_untracked(|w| {
            w.active_tab().map_or_else(
                || "untitled.typ".to_owned(),
                |t| match &t.kind {
                    TabKind::File { path: Some(p) } => p.clone(),
                    _ => t.title.clone(),
                },
            )
        })
    };

    let refresh_review_and_snapshots = move || {
        let key = active_file_key();
        let (comments, snaps) = services.with(|s| {
            let c: Vec<ReviewComment> = s
                .review_comments
                .comments_for_file(&key)
                .into_iter()
                .cloned()
                .collect();
            let sn: Vec<DocumentSnapshot> = s
                .snapshot_history
                .snapshots_for_file(&key)
                .into_iter()
                .cloned()
                .collect();
            (c, sn)
        });
        active_review_comments.set(comments);
        active_snapshots.set(snaps);
    };
    refresh_review_and_snapshots();

    let save_typst_experience = move || {
        services.with_mut(|mut s| {
            s.user_settings.typst_smooth_scrolling = smooth_scrolling.get_untracked();
            s.user_settings.typst_math_conceal_enabled = math_conceal_enabled.get_untracked();
            s.user_settings.typst_math_conceal_mode = math_conceal_mode.get_untracked();
            s.user_settings.typst_auto_renumber_lists = auto_renumber_lists.get_untracked();
            s.user_settings.typst_hover_periscope = hover_periscope.get_untracked();
            s.user_settings.typst_preserve_images_in_dark = preserve_images_in_dark.get_untracked();
            s.user_settings.typst_prose_shortcuts = prose_shortcuts.get_untracked();
            s.user_settings.typst_auto_expand_math_snippets =
                auto_expand_math_snippets.get_untracked();
            s.save_typst_experience_settings();
        });
    };

    // 60/120 Hz silky-smooth editor scroll pump (frame-rate independent exponential glide).
    let pump_smooth_scroll = move || {
        if smooth_scroll_pumping.get_untracked() {
            return;
        }
        smooth_scroll_pumping.set(true);
        spawn(async move {
            let mut last_tick = std::time::Instant::now();
            loop {
                next_frame().await;
                let now = std::time::Instant::now();
                let dt_secs = now.saturating_duration_since(last_tick).as_secs_f32();
                last_tick = now;
                let dt_factor = (dt_secs * 60.0).clamp(0.1, 4.0);
                let mut next_y = None;
                let mut still_animating = false;
                smooth_scroll.update(|st| {
                    next_y = st.step_frame(dt_factor);
                    still_animating = st.animating;
                });
                if let Some(y) = next_y
                    && let Some(api) = editor_ref.api::<EditorApi>()
                {
                    let x = editor_scroll_x.get_untracked();
                    api.set_scroll_offset(nsh_core::geometry::point(px(x), px(y)));
                }
                if !still_animating {
                    break;
                }
            }
            smooth_scroll_pumping.set(false);
        });
    };

    // 60/120 Hz silky-smooth editor & preview zoom pump with viewport-center scroll anchoring.
    let pump_smooth_zoom = move || {
        if smooth_zoom_pumping.get_untracked() {
            return;
        }
        smooth_zoom_pumping.set(true);
        spawn(async move {
            loop {
                next_frame().await;
                let old_pt = editor_font_size.get_untracked();
                let mut updated = false;
                let mut next_pt = old_pt;
                let mut next_pct = typst_zoom_f32.get_untracked();
                let mut still_animating = false;
                smooth_zoom.update(|z| {
                    let (u, pt, pct) = z.step_frame();
                    updated = u;
                    next_pt = pt;
                    next_pct = pct;
                    still_animating = z.animating;
                });
                if updated {
                    if (next_pt - old_pt).abs() > 0.001 {
                        let old_y = editor_ref
                            .api::<EditorApi>()
                            .map_or(0.0, |api| api.scroll_offset().y.0);
                        let vh = editor_viewport_h.get_untracked();
                        let anchored_y = compute_anchored_scroll_y(old_y, old_pt, next_pt, vh);
                        editor_font_size.set(next_pt);
                        if let Some(api) = editor_ref.api::<EditorApi>() {
                            let x = editor_scroll_x.get_untracked();
                            smooth_scroll.update(|st| {
                                st.suppress_next_scroll_events =
                                    st.suppress_next_scroll_events.saturating_add(1);
                                st.visual_y = anchored_y;
                                st.target_y = anchored_y;
                                st.animating = false;
                            });
                            api.set_scroll_offset(nsh_core::geometry::point(px(x), px(anchored_y)));
                        }
                    }
                    typst_zoom_f32.set(next_pct);
                    let rounded_pct = next_pct.round().clamp(50.0, 300.0) as u32;
                    if typst_zoom.get_untracked() != rounded_pct {
                        typst_zoom.set(rounded_pct);
                    }
                }
                if !still_animating {
                    break;
                }
            }
            smooth_zoom_pumping.set(false);
        });
    };

    let make_preview_signals = move || TypstPreviewSignals {
        live_state: typst_live,
        zoom_percent: typst_zoom,
        zoom_f32: typst_zoom_f32,
        preview_dark: typst_preview_dark,
        preserve_images_in_dark,
        slide_mode: typst_slide_mode,
        icon_size_px: typst_icon_size_px,
        pinned_main: typst_pinned_main,
        typst_path_input,
        tinymist_path_input,
        selection: preview_selection,
        jump_flash: preview_jump_flash,
        search: preview_search,
        layout_split: preview_layout_split,
        goto_page_input: preview_goto_page_input,
        current_page: preview_current_page,
        viewport_size: preview_viewport_size,
        scroll_ref: preview_scroll_ref,
    };

    let apply_current_theme = move || {
        let idx = family_idx.get_untracked() % FAMILIES.len();
        let is_dark = dark_mode.get_untracked();
        let appearance = if is_dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        apply_theme(ThemeChoice {
            family_id: FAMILIES[idx].id,
            appearance,
            ..Default::default()
        });
        services.with_mut(|mut s| s.save_theme_preference(FAMILIES[idx].id, is_dark));
    };
    apply_current_theme();

    // Lazily extracts selectable PDF text layers for `tab_id` off the UI thread (deduplicated per
    // tab so large 147-page documents never spawn repeated cold PDF compiles on every edit).
    let request_text_layers_for_tab = move |tab_id: workbench::TabId| {
        if text_layer_loading_tabs.with_untracked(|set| set.contains(&tab_id.0)) {
            return;
        }
        let Some(typst_bin) =
            services.with_mut(|mut s| s.ensure_typst_binary_fast().map(|tool| tool.path))
        else {
            return;
        };
        let tab_info = wb.with_untracked(|w| {
            w.tabs.iter().find(|t| t.id == tab_id).map(|t| {
                let dir = match &t.kind {
                    TabKind::File { path: Some(pb) } => std::path::Path::new(pb)
                        .parent()
                        .filter(|d| !d.as_os_str().is_empty())
                        .map(std::path::Path::to_path_buf),
                    _ => None,
                };
                (t.content.clone(), dir)
            })
        });
        let Some((src_now, wdir)) = tab_info else {
            return;
        };
        let gate = services.with(|s| s.net_gate.clone());
        text_layer_loading_tabs.update(|set| {
            set.insert(tab_id.0);
        });
        spawn(async move {
            let layers = blocking(move || {
                extract_typst_pdf_text_layers(&typst_bin, &src_now, wdir.as_deref(), &gate)
            })
            .await
            .unwrap_or_default();
            text_layer_loading_tabs.update(|set| {
                set.remove(&tab_id.0);
            });
            if !layers.is_empty() && preview_area.with_untracked(|p| p.has_tab(tab_id)) {
                preview_area.update(|p| {
                    if let Some(entry) = p.typst_states.get_mut(&tab_id) {
                        entry.text_layers = layers.clone();
                    }
                });
                if preview_area.with_untracked(|p| p.active_source_id == Some(tab_id)) {
                    typst_live.update(|st| {
                        st.text_layers = layers;
                    });
                }
            }
        });
    };

    let request_text_layers_for_active_preview = move || {
        if let Some(tid) = preview_area.with_untracked(|p| p.active_source_id) {
            request_text_layers_for_tab(tid);
        }
    };

    // Instant incremental live preview backed by a single active persistent warm `typst watch`
    // (direct-file high-DPI PNG with hibernation on background tabs, zero polling via Condvar
    // Starts/updates the zero-subprocess native in-process Typst 0.15.1 engine for `tab_id`
    // (extracting crisp direct-file PNG pages, clickable internal/external links, native page text
    // layers, and optional live HTML preview completely in-process without spawning `typst.exe`).
    let start_typst_preview_for_tab = move |tab_id: workbench::TabId, source: String| {
        let (file_path, file_dir): (Option<PathBuf>, Option<PathBuf>) = wb.with_untracked(|w| {
            w.tabs
                .iter()
                .find(|t| t.id == tab_id)
                .and_then(|t| match &t.kind {
                    TabKind::File { path: Some(p) } => {
                        let pb = PathBuf::from(p);
                        let dir = pb
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .map(std::path::Path::to_path_buf);
                        Some((Some(pb), dir))
                    }
                    _ => None,
                })
                .unwrap_or((None, None))
        });

        let dark_now = typst_preview_dark.get_untracked();
        let preserve_dark = preserve_images_in_dark.get_untracked();
        let inproc_dark = dark_now && preserve_dark;
        let zoom_now = typst_zoom_f32.get_untracked();
        let target_scale = ((zoom_now / 100.0) * 2.0).clamp(1.5, 4.0);
        let html_mode_now = preview_area
            .with_untracked(|p| p.typst_state_for(tab_id).html_preview_mode)
            || typst_live.with_untracked(|s| s.html_preview_mode);

        let (session, ws_root) = services.with_mut(|mut s| {
            s.sync_typst_source_to_lsp(&source);
            let sess = s.in_process_typst_for_tab(tab_id.0);
            let root = file_dir.clone().unwrap_or_else(|| s.workspace_root.clone());
            (sess, root)
        });
        let entry_path = file_path.unwrap_or_else(|| ws_root.join("paper.typ"));

        let next_seq = inproc_compile_seq.get_untracked().wrapping_add(1);
        inproc_compile_seq.set(next_seq);

        preview_area.update(|p| {
            let entry = p.typst_states.entry(tab_id).or_default();
            entry.in_process_active = true;
            if entry.pages.is_empty() {
                entry.compiling = true;
            }
        });
        if preview_area.with_untracked(|p| p.active_source_id == Some(tab_id)) {
            typst_live.update(|st| {
                st.in_process_active = true;
                if st.pages.is_empty() {
                    st.compiling = true;
                }
            });
        }

        spawn(async move {
            let sess_clone = Arc::clone(&session);
            let root_clone = ws_root.clone();
            let entry_clone = entry_path.clone();
            let src_clone = source.clone();
            let outcome = blocking(move || {
                let paged = sess_clone.compile_paged(
                    &root_clone,
                    &entry_clone,
                    &src_clone,
                    target_scale,
                    inproc_dark,
                );
                let html = if html_mode_now {
                    sess_clone
                        .compile_html(&root_clone, &entry_clone, &src_clone)
                        .ok()
                } else {
                    None
                };
                (paged, html)
            })
            .await;

            if inproc_compile_seq.get_untracked() != next_seq {
                return;
            }
            if let Ok((res, html_opt)) = outcome {
                let count = res.pages.len();
                let ms = res.compile_time_ms;
                let ok = res.succeeded;
                preview_area.update(|p| {
                    let entry = p.typst_states.entry(tab_id).or_default();
                    entry.apply_in_process_result(res.clone());
                    if let Some(h) = &html_opt {
                        entry.html_source = h.html_source.clone();
                        entry.html_preview_markdown = h.preview_markdown.clone();
                    }
                });
                if preview_area.with_untracked(|p| p.active_source_id == Some(tab_id)) {
                    typst_live.update(|st| {
                        st.apply_in_process_result(res);
                        if let Some(h) = html_opt {
                            st.html_source = h.html_source;
                            st.html_preview_markdown = h.preview_markdown;
                        }
                    });
                    if ok && count > 0 {
                        let cur_toast = toast_status.get_untracked();
                        if matches!(cur_toast.as_str(), "Ready" | "Edited")
                            || cur_toast.starts_with("Typst live:")
                        {
                            toast_status.set(SharedString::from(format!(
                                "Typst live: {count}p in {ms}ms"
                            )));
                        }
                    }
                }
            } else {
                typst_live.update(|st| st.compiling = false);
            }
        });
    };

    // Re-rasterizes visible preview pages directly from cached `Arc<PagedDocument>` at crisp
    // zoom-exact resolution (`1.5..=6.0 px/pt`) once smooth zoom settles (zero recompilation).
    let on_zoom_settled_preview = move |lo: usize, hi: usize, pixel_per_pt: f32| {
        let target_tab = preview_area
            .with_untracked(|p| p.active_source_id)
            .or_else(|| active_tab_id.get_untracked());
        let Some(tid) = target_tab else {
            return;
        };
        let Some(session) = services.with(|s| s.get_in_process_typst_for_tab(tid.0)) else {
            return;
        };
        let dark = typst_preview_dark.get_untracked() && preserve_images_in_dark.get_untracked();
        spawn(async move {
            let updated_pages = blocking(move || {
                let mut out = Vec::new();
                let count = session.cached_page_count();
                if count == 0 {
                    return out;
                }
                let end = hi.min(count.saturating_sub(1));
                for idx in lo..=end {
                    if let Some(page) = session.render_page_at_scale(idx, pixel_per_pt, dark) {
                        out.push(page);
                    }
                }
                out
            })
            .await
            .unwrap_or_default();
            if updated_pages.is_empty() {
                return;
            }
            preview_area.update(|p| {
                if let Some(entry) = p.typst_states.get_mut(&tid) {
                    for up in &updated_pages {
                        if let Some(slot) = entry.pages.get_mut(up.page_index) {
                            *slot = up.clone();
                        }
                    }
                }
            });
            if preview_area.with_untracked(|p| p.active_source_id == Some(tid)) {
                typst_live.update(|st| {
                    for up in updated_pages {
                        if let Some(slot) = st.pages.get_mut(up.page_index) {
                            *slot = up;
                        }
                    }
                });
            }
        });
    };

    // Opens a clicked external URL from a Typst preview page safely, honoring Air-Gapped Offline Mode.
    let on_open_external_url = move |url: String| {
        if offline_mode.get_untracked() {
            toast_status.set(SharedString::from(format!(
                "Blocked external link in Offline Mode: {url}"
            )));
            return;
        }
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("mailto:"))
        {
            toast_status.set(SharedString::from("Blocked unsupported URL scheme"));
            return;
        }
        toast_status.set(SharedString::from(format!("Opening {url}")));
        let target = url.clone();
        spawn(async move {
            let _ = blocking(move || open_url_in_os_browser(&target)).await;
        });
    };

    // Debounced background refresh of Tinymist LSP inlay hints, semantic tokens, and folding ranges.
    let refresh_typst_lsp_decorations = move || {
        if active_lang.get_untracked().as_str() != "typst" {
            if !lsp_inlay_hints.with_untracked(Vec::is_empty) {
                lsp_inlay_hints.set(Vec::new());
            }
            if !lsp_semantic_tokens.with_untracked(Vec::is_empty) {
                lsp_semantic_tokens.set(Vec::new());
            }
            if !lsp_folding_ranges.with_untracked(Vec::is_empty) {
                lsp_folding_ranges.set(Vec::new());
            }
            return;
        }
        let Some((lsp, uri)) = services.with(|s| s.tinymist_lsp_handle()) else {
            return;
        };
        let end_line = buffer_text.with_untracked(|s| s.lines().count() as u32);
        let seq = lsp_decor_seq.get_untracked().wrapping_add(1);
        lsp_decor_seq.set(seq);
        spawn(async move {
            timer(Duration::from_millis(180)).await;
            if lsp_decor_seq.get_untracked() != seq {
                return;
            }
            let res = blocking(move || {
                let hints = ShellServices::query_lsp_inlay_hints(&lsp, &uri, end_line);
                let sem = ShellServices::query_lsp_semantic_tokens(&lsp, &uri);
                let folds = ShellServices::query_lsp_folding_ranges(&lsp, &uri);
                (hints, sem, folds)
            })
            .await;
            if lsp_decor_seq.get_untracked() != seq {
                return;
            }
            if let Ok((hints, sem, folds)) = res {
                lsp_inlay_hints.set(hints);
                lsp_semantic_tokens.set(sem);
                lsp_folding_ranges.set(folds);
            }
        });
    };

    // Queries live Signature Help (`textDocument/signatureHelp` + offline Typst doc fallback).
    let refresh_signature_help_at = move |line: u32, col: u32, force_toast_on_empty: bool| {
        if active_lang.get_untracked().as_str() != "typst" {
            signature_help_state.update(|s| s.open = false);
            return;
        }
        let src = buffer_text.get_untracked();
        let lsp_opt = services.with(|s| s.tinymist_lsp_handle());
        spawn(async move {
            let help = blocking(move || {
                let (lsp_ref, uri) = match lsp_opt.as_ref() {
                    Some((l, u)) => (Some(l), u.as_str()),
                    None => (None, "file:///paper.typ"),
                };
                ShellServices::query_lsp_signature_help(lsp_ref, uri, &src, line, col)
            })
            .await
            .ok()
            .flatten();
            if let Some(help) = help {
                signature_help_state.set(SignatureHelpState { open: true, help });
            } else {
                signature_help_state.update(|s| s.open = false);
                if force_toast_on_empty {
                    toast_status.set(SharedString::from("No signature help at cursor"));
                }
            }
        });
    };

    // Opens the Interactive Color Picker Popover for any `rgb(...)`/`luma(...)`/`oklch(...)`
    // literal covering `byte_offset` in the active Typst buffer.
    let open_color_picker_at_byte = move |byte_offset: usize, x: f32, y: f32| -> bool {
        if active_lang.get_untracked().as_str() != "typst" {
            return false;
        }
        let src = buffer_text.get_untracked();
        let swatches = extract_typst_color_swatches(&src);
        let hit = swatches
            .into_iter()
            .find(|sw| byte_offset >= sw.byte_start && byte_offset <= sw.byte_end);
        let Some(sw) = hit else {
            return false;
        };
        let orig_lit = src
            .get(sw.byte_start..sw.byte_end)
            .unwrap_or("rgb(\"#2563eb\")")
            .to_owned();
        let mut st = ColorPickerState {
            open: true,
            x,
            y,
            byte_start: sw.byte_start,
            byte_end: sw.byte_end,
            original_literal: orig_lit,
            orig_rgb: (sw.r, sw.g, sw.b),
            r: sw.r,
            g: sw.g,
            b: sw.b,
            hex_input: String::new(),
        };
        st.set_rgb(sw.r, sw.g, sw.b);
        color_picker_state.set(st);
        true
    };

    let trigger_typst_compile = move || {
        if let Some(tid) = active_tab_id.get_untracked() {
            let src = buffer_text.get_untracked();
            start_typst_preview_for_tab(tid, src);
        }
    };

    let select_preview_tab = move |tab_id: workbench::TabId| {
        preview_selection.set(PreviewSelectionState::default());
        preview_area.update(|p| {
            if p.has_tab(tab_id) {
                p.active_source_id = Some(tab_id);
            }
        });
        let kind = preview_area.with_untracked(|p| {
            p.tabs
                .iter()
                .find(|t| t.source_tab_id == tab_id)
                .map(|t| t.kind)
        });
        match kind {
            Some(PreviewKind::Typst) => {
                // Hibernate every OTHER tab's `typst.exe` & `tinymist.exe` immediately so RAM
                // stays minimal while the target tab's disk-cached PNGs render in 0ms!
                services.with_mut(|mut s| s.hibernate_other_typst_sessions(Some(tab_id.0)));
                let cached = preview_area.with_untracked(|p| p.typst_state_for(tab_id));
                typst_live.set(cached);
                preview_scroll_ref.scroll_to(nsh_core::geometry::point(px(0.0), px(0.0)), false);
            }
            Some(PreviewKind::Markdown) => {
                services.with_mut(|mut s| s.hibernate_other_typst_sessions(None));
                if md_mode.get_untracked() == MarkdownViewMode::SourceOnly {
                    md_mode.set(MarkdownViewMode::Split);
                }
            }
            None => {}
        }
    };

    let close_preview_tab = move |tab_id: workbench::TabId| {
        preview_area.update(|p| {
            p.close_tab(tab_id);
        });
        services.with_mut(|mut s| s.release_typst_watch_for_tab(tab_id.0));
        let next_active = preview_area.with_untracked(|p| p.active_tab().cloned());
        if let Some(next_tab) = next_active {
            if next_tab.kind == PreviewKind::Typst {
                let cached =
                    preview_area.with_untracked(|p| p.typst_state_for(next_tab.source_tab_id));
                typst_live.set(cached);
            }
        } else {
            typst_live.update(|st| {
                st.pages.clear();
                st.watch_active = false;
                st.compiling = false;
            });
        }
    };

    // Opens or focuses the live preview tab to the right for the active Typst or Markdown file
    // (`Ctrl+K V`, `Ctrl+K Ctrl+V`, `Ctrl+Shift+V`). Always works for both Typst and Markdown!
    let open_preview_for_active_tab = move || {
        home_open.set(false);
        hex_mode.set(false);
        let tab_info = wb.with_untracked(|w| {
            w.active_tab().map(|t| {
                (
                    t.id,
                    t.title.clone(),
                    t.language.clone(),
                    matches!(t.kind, TabKind::BufferNote { .. }),
                )
            })
        });
        let Some((tid, title, tab_lang, is_note)) = tab_info else {
            toast_status.set(SharedString::from("No active document to preview"));
            return;
        };
        let live_lang = active_lang.get_untracked();
        let kind = detect_preview_kind(live_lang.as_str(), &title, is_note)
            .or_else(|| detect_preview_kind(&tab_lang, &title, is_note));
        match kind {
            Some(PreviewKind::Typst) => {
                if live_lang.as_str() != "typst" {
                    ensure_pygments_highlighter("typst");
                    wb.update(|w| {
                        if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tid) {
                            t.language = "typst".to_owned();
                        }
                    });
                    active_lang.set(SharedString::from("typst"));
                }
                preview_selection.set(PreviewSelectionState::default());
                preview_area.update(|p| {
                    p.open_or_focus(tid, title.clone(), PreviewKind::Typst);
                });
                let cached = preview_area.with_untracked(|p| p.typst_state_for(tid));
                typst_live.set(cached);
                preview_scroll_ref.scroll_to(nsh_core::geometry::point(px(0.0), px(0.0)), false);
                let src = buffer_text.get_untracked();
                start_typst_preview_for_tab(tid, src);
                toast_status.set(SharedString::from(format!("Preview opened: {title}")));
            }
            Some(PreviewKind::Markdown) => {
                if !is_markdown_document(live_lang.as_str(), &title, false) {
                    ensure_pygments_highlighter("markdown");
                    wb.update(|w| {
                        if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tid) {
                            t.language = "markdown".to_owned();
                        }
                    });
                    active_lang.set(SharedString::from("markdown"));
                }
                if md_mode.get_untracked() == MarkdownViewMode::SourceOnly {
                    md_mode.set(MarkdownViewMode::Split);
                }
                preview_area.update(|p| {
                    p.open_or_focus(tid, title.clone(), PreviewKind::Markdown);
                });
                toast_status.set(SharedString::from(format!("Preview opened: {title}")));
            }
            None => {
                toast_status.set(SharedString::from(
                    "Preview is available for Typst (.typ) and Markdown (.md) files",
                ));
            }
        }
    };

    let refresh_typst_fonts = move || {
        let svc = services;
        toast_status.set(SharedString::from(
            "Scanning Typst project & system fonts...",
        ));
        spawn(async move {
            let (project_fonts, sys_fonts) =
                svc.with_mut(|mut s| s.list_project_and_system_fonts());
            let p_count = project_fonts.len();
            let s_count = sys_fonts.len();
            typst_project_fonts.set(project_fonts);
            typst_available_fonts.set(sys_fonts);
            typst_bib_entries.set(svc.with(|s| s.collect_workspace_bib_entries()));
            if let Some((lsp, _uri)) = svc.with(|s| s.tinymist_lsp_handle()) {
                let pkgs = blocking(move || ShellServices::query_lsp_packages(&lsp))
                    .await
                    .unwrap_or_default();
                if !pkgs.is_empty() {
                    typst_packages.set(pkgs);
                }
            }
            toast_status.set(SharedString::from(format!(
                "Loaded {p_count} project + {s_count} system font(s)"
            )));
        });
    };

    let sync_typst_toolchain_state = move || {
        let (det_typst, det_tinymist, pid) = services.with_mut(|mut s| s.ensure_typst_toolchain());
        typst_live.update(|st| {
            st.detected_typst = det_typst;
            st.detected_tinymist = det_tinymist;
            st.tinymist_pid = pid;
        });
        typst_bib_entries.set(services.with(|s| s.collect_workspace_bib_entries()));
        if let Some((lsp, _uri)) = services.with(|s| s.tinymist_lsp_handle()) {
            spawn(async move {
                let pkgs = blocking(move || ShellServices::query_lsp_packages(&lsp))
                    .await
                    .unwrap_or_default();
                if !pkgs.is_empty() {
                    typst_packages.set(pkgs);
                }
            });
        }
    };

    let persist_editor_prefs = move || {
        services.with_mut(|mut s| {
            s.save_editor_preferences(
                word_wrap.get_untracked(),
                spell_check_enabled.get_untracked(),
                show_whitespaces.get_untracked(),
                show_line_numbers.get_untracked(),
            );
        });
    };

    let open_or_refresh_typst_assist = move |force_open: bool| {
        let source = buffer_text.get_untracked();
        let cursor_pos = editor_ref
            .api::<EditorApi>()
            .and_then(|api| api.selections().last().map(|s| s.head))
            .unwrap_or_default();
        let cursor_byte = utf16_pos_to_byte_offset(&source, cursor_pos.line, cursor_pos.column);
        let cursor_ctx = detect_typst_context(&source, cursor_byte);
        let prefix = extract_identifier_at_end(&source[..cursor_byte]).unwrap_or_default();
        let bibs = typst_bib_entries.get_untracked();
        let user_snips = services.with(|s| s.user_typst_snippets.clone());
        if force_open {
            typst_assist.update(|a| {
                a.open = true;
                a.query = prefix.clone();
                a.selected_index = 0;
                a.cursor_ctx = cursor_ctx;
                a.bib_entries = bibs;
                a.user_snippets = user_snips;
            });
        } else if typst_assist.with_untracked(|a| a.open) {
            typst_assist.update(|a| {
                a.query = prefix.clone();
                a.selected_index = 0;
                a.cursor_ctx = cursor_ctx;
                a.bib_entries = bibs;
                a.user_snippets = user_snips;
            });
        } else {
            return;
        }
        if let Some((lsp, uri)) = services.with(|s| s.tinymist_lsp_handle()) {
            spawn(async move {
                let res =
                    blocking(move || ShellServices::query_lsp_assist_sync(&lsp, &uri, &source))
                        .await;
                if let Ok((items, hover)) = res {
                    typst_assist.update(|a| {
                        a.lsp_items = items;
                        a.lsp_hover = hover;
                    });
                }
            });
        }
    };

    let save_toolchain_paths = move || {
        let typst_raw = typst_path_input.get_untracked();
        let tinymist_raw = tinymist_path_input.get_untracked();
        let (det_typst, det_tinymist, pid) =
            services.with_mut(|mut s| s.update_typst_toolchain_paths(typst_raw, tinymist_raw));
        let found_typst = det_typst.is_some();
        typst_watch_rev.set(0);
        typst_live.update(|st| {
            st.detected_typst = det_typst;
            st.detected_tinymist = det_tinymist;
            st.tinymist_pid = pid;
            st.watch_active = false;
            st.error_text = None;
        });
        if found_typst && active_lang.get_untracked().as_str() == "typst" {
            trigger_typst_compile();
        }
        toast_status.set(SharedString::from(if found_typst {
            "Saved Typst / Tinymist paths"
        } else {
            "Saved paths (typst binary not found at path)"
        }));
    };

    let auto_detect_toolchain_paths = move || {
        typst_path_input.set(String::new());
        tinymist_path_input.set(String::new());
        save_toolchain_paths();
    };

    // Fast keystroke handler invoked directly by `editor().on_change(...)`:
    // Avoids bouncing text back into `editor().value(...)` and avoids mutating `wb` on every
    // keystroke (only flipping `dirty` on the clean->dirty transition) for instant 0ms typing!
    let services_for_edit = services;
    let on_editor_text_changed = move |next: String, status: &'static str| {
        buffer_text.set(next.clone());
        rope_state.set(Rope::from_text(&next));

        let active_meta = wb.with_untracked(|w| {
            w.active_tab().map(|tab| {
                let note_id = match &tab.kind {
                    TabKind::BufferNote { note_id, .. } => Some(note_id.clone()),
                    _ => None,
                };
                (tab.dirty, note_id)
            })
        });
        if let Some((was_dirty, note_id)) = active_meta {
            if !was_dirty {
                wb.update(|w| {
                    if let Some(tab) = w.active_tab_mut() {
                        tab.dirty = true;
                        tab.content = next.clone();
                    }
                });
            }
            if let Some(nid) = note_id {
                services_for_edit.with_mut(|mut s| s.save_persistent_note_content(&nid, &next));
                notes_revision.update(|r| *r += 1);
            }
        }
        if active_lang.get_untracked().as_str() == "typst"
            && services_for_edit.with(|s| s.user_settings.typst_auto_compile)
        {
            if let Some(tid) = active_tab_id.get_untracked()
                && preview_area.with_untracked(|p| p.has_tab(tid))
            {
                start_typst_preview_for_tab(tid, next.clone());
            }
            open_or_refresh_typst_assist(false);
            refresh_typst_lsp_decorations();
            if let Some(api) = editor_ref.api::<EditorApi>()
                && let Some(sel) = api.selections().last()
            {
                let byte_off = utf16_pos_to_byte_offset(&next, sel.head.line, sel.head.column);
                let prev_ch = next[..byte_off].chars().next_back();
                if matches!(prev_ch, Some('(' | ',')) {
                    refresh_signature_help_at(sel.head.line, sel.head.column, false);
                } else if prev_ch == Some(')') && signature_help_state.with_untracked(|s| s.open) {
                    signature_help_state.update(|s| s.open = false);
                }
            }
        }
        toast_status.set(SharedString::from(status));
    };

    // Programmatic full-buffer replacement (Format, Line Ops, Template, Markdown Task Toggle):
    // Updates BOTH the live `EditorApi` (preserving Undo!) and the reactive buffer state.
    let apply_buffer_edit = move |next: String, status: &'static str| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            api.set_value(next.clone());
        }
        wb.update(|w| {
            if let Some(tab) = w.active_tab_mut() {
                tab.content = next.clone();
                tab.dirty = true;
            }
        });
        on_editor_text_changed(next, status);
    };

    // Inserts a Typst symbol, command snippet, `#import`, or font rule directly at the editor caret!
    let insert_snippet_at_caret = move |snippet: String, status: &'static str| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            api.insert(snippet);
            let updated = api.value();
            on_editor_text_changed(updated, status);
        } else {
            let mut next = buffer_text.get_untracked();
            if !next.is_empty() && !next.ends_with('\n') && !next.ends_with(' ') {
                next.push(' ');
            }
            next.push_str(&snippet);
            apply_buffer_edit(next, status);
        }
    };

    // Selection-aware transform: replaces ONLY the selected text (as a single undoable edit)
    // when text is selected; otherwise transforms the entire active buffer cleanly.
    let apply_selection_or_buffer = move |transform: fn(&str) -> String, status: &'static str| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            let sel = api.selected_text();
            if !sel.is_empty() {
                let replaced = transform(&sel);
                api.insert(replaced);
                let updated = api.value();
                selected_text_sig.set(String::new());
                on_editor_text_changed(updated, status);
                return;
            }
        }
        let next = transform(&buffer_text.get_untracked());
        apply_buffer_edit(next, status);
    };

    let apply_selection_or_buffer_result =
        move |transform: fn(&str) -> Result<String, &'static str>, status: &'static str| {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let sel = api.selected_text();
                if !sel.is_empty() {
                    match transform(&sel) {
                        Ok(replaced) => {
                            api.insert(replaced);
                            let updated = api.value();
                            selected_text_sig.set(String::new());
                            on_editor_text_changed(updated, status);
                        }
                        Err(msg) => toast_status.set(SharedString::from(msg)),
                    }
                    return;
                }
            }
            let current = buffer_text.get_untracked();
            match transform(&current) {
                Ok(next) => apply_buffer_edit(next, status),
                Err(msg) => toast_status.set(SharedString::from(msg)),
            }
        };

    // Replaces a single misspelled word in-place using exact UTF-16 editor coordinates.
    let replace_word_span = move |span: WordSpanAtCursor, replacement: String| {
        let msg = format!("Corrected \"{}\" → \"{}\"", span.word, replacement);
        if let Some(api) = editor_ref.api::<EditorApi>() {
            let range = EditorRange::new(
                EditorPosition::new(span.line, span.start_col),
                EditorPosition::new(span.line, span.end_col),
            );
            api.edit(vec![EditorEdit::new(range, replacement)]);
            let updated = api.value();
            on_editor_text_changed(updated, "Applied spelling suggestion");
            toast_status.set(SharedString::from(msg));
            return;
        }
        let mut current = buffer_text.get_untracked();
        if span.byte_start <= span.byte_end && span.byte_end <= current.len() {
            current.replace_range(span.byte_start..span.byte_end, &replacement);
            apply_buffer_edit(current, "Applied spelling suggestion");
            toast_status.set(SharedString::from(msg));
        }
    };

    let replace_spell_issue = move |iss: SpellIssue, replacement: String| {
        replace_word_span(
            WordSpanAtCursor {
                word: iss.word,
                line: iss.line,
                start_col: iss.start_col,
                end_col: iss.end_col,
                byte_start: iss.byte_start,
                byte_end: iss.byte_end,
            },
            replacement,
        );
    };

    let add_word_to_dict = move |word: String| {
        services.with_mut(|mut s| s.add_word_to_dictionary(&word));
        spell_rev.update(|r| *r = r.wrapping_add(1));
        toast_status.set(SharedString::from(format!(
            "Added \"{word}\" to custom dictionary"
        )));
    };

    let ignore_word_session = move |word: String| {
        services.with_mut(|mut s| s.ignore_spelling_word(&word));
        spell_rev.update(|r| *r = r.wrapping_add(1));
        toast_status.set(SharedString::from(format!(
            "Ignored \"{word}\" for this session"
        )));
    };

    let jump_to_line_col = move |line: u32, col: u32| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            let max_line = u32::try_from(buffer_text.get_untracked().lines().count())
                .unwrap_or(1)
                .saturating_sub(1);
            let target_line = line.min(max_line);
            let pos = EditorPosition::new(target_line, col);
            api.set_selections(vec![EditorSelection::caret(pos)]);
            if smooth_scrolling.get_untracked() {
                let lh = editor_font_size.get_untracked() * 1.54;
                let vh = editor_viewport_h.get_untracked();
                let max_y = editor_scroll_max_y.get_untracked();
                let dest_y = ((target_line as f32) * lh - vh * 0.35).clamp(0.0, max_y);
                let cur_y = api.scroll_offset().y.0;
                smooth_scroll.update(|st| {
                    st.visual_y = cur_y;
                    st.scroll_smoothly_to(dest_y, max_y);
                });
                pump_smooth_scroll();
            } else {
                api.reveal_position(pos, true);
            }
            api.focus();
            toast_status.set(SharedString::from(format!(
                "Jumped to line {}, col {}",
                target_line + 1,
                col + 1
            )));
        }
    };

    let apply_typst_edit_plan = move |plan: EditPlan, status: &'static str| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            if !plan.edits.is_empty() {
                let edits: Vec<EditorEdit> = plan
                    .edits
                    .iter()
                    .map(|e| {
                        EditorEdit::new(
                            EditorRange::new(
                                EditorPosition::new(e.range.start.line, e.range.start.col),
                                EditorPosition::new(e.range.end.line, e.range.end.col),
                            ),
                            e.new_text.clone(),
                        )
                    })
                    .collect();
                api.edit(edits);
            }
            if !plan.selections.is_empty() {
                let sels: Vec<EditorSelection> = plan
                    .selections
                    .iter()
                    .map(|r| {
                        EditorSelection::new(
                            EditorPosition::new(r.start.line, r.start.col),
                            EditorPosition::new(r.end.line, r.end.col),
                        )
                    })
                    .collect();
                api.set_selections(sels);
            }
            let updated = api.value();
            on_editor_text_changed(updated, status);
        }
    };

    let expand_and_start_snippet = move |replace_range: EditorRange,
                                         body: &str,
                                         status: &'static str| {
        let expanded = expand_snippet(body, &SnippetContext::default());
        if let Some(api) = editor_ref.api::<EditorApi>() {
            let current = api.value();
            let start_byte = utf16_pos_to_byte_offset(
                &current,
                replace_range.start.line,
                replace_range.start.column,
            );
            api.edit(vec![EditorEdit::new(replace_range, expanded.text.clone())]);
            let updated = api.value();
            let session = SnippetSession::from_expanded(start_byte, &expanded);
            if session.is_active() {
                if let Some((sel_s, sel_e)) = session.primary_range() {
                    let p_start = byte_offset_to_utf16_pos(&updated, sel_s);
                    let p_end = byte_offset_to_utf16_pos(&updated, sel_e);
                    api.set_selections(vec![EditorSelection::new(p_start, p_end)]);
                }
                snippet_session.set(Some(session));
            } else {
                let end_pos = byte_offset_to_utf16_pos(&updated, start_byte + expanded.text.len());
                api.set_selections(vec![EditorSelection::caret(end_pos)]);
                snippet_session.set(None);
            }
            on_editor_text_changed(updated, status);
        }
    };

    let open_context_menu_at = move |x: f32, y: f32, pos: EditorPosition| {
        let buf = buffer_text.get_untracked();
        let sel = editor_ref
            .api::<EditorApi>()
            .map(|api| api.selected_text())
            .unwrap_or_default();
        let sel_stats = compute_text_stats(&sel);
        let active_title =
            wb.with_untracked(|w| w.active_tab().map_or_else(String::new, |t| t.title.clone()));
        let is_typst_now = is_typst_document(active_lang.get_untracked().as_str(), &active_title);
        let (misspelled_word, suggestions) = if spell_check_enabled.get_untracked() {
            if let Some(word_span) = SpellChecker::word_at_position(&buf, pos.line, pos.column) {
                let is_ok = services.with(|s| s.spell_checker.is_correct(&word_span.word));
                if !is_ok {
                    let sugs = services.with(|s| s.spell_checker.suggest(&word_span.word, 5));
                    (Some(word_span), sugs)
                } else {
                    (None, Vec::new())
                }
            } else {
                (None, Vec::new())
            }
        } else {
            (None, Vec::new())
        };
        context_menu.set(EditorContextMenuState {
            open: true,
            x,
            y,
            misspelled_word,
            suggestions,
            has_selection: !sel.is_empty(),
            selection_words: sel_stats.words,
            selection_chars: sel_stats.chars,
            is_typst: is_typst_now,
        });
    };

    let handle_typst_export = move |action: TypstExportAction| {
        let source = buffer_text.get_untracked();
        let title = wb.with_untracked(|w| {
            w.active_tab()
                .map_or_else(|| "paper.typ".to_owned(), |t| t.title.clone())
        });
        let svc = services;
        toast_status.set(SharedString::from(format!(
            "Exporting {}...",
            action.label()
        )));
        let res = svc.with_mut(|mut s| s.export_typst_document(&source, &title, action));
        match res {
            Ok(out_path) => {
                toast_status.set(SharedString::from(format!(
                    "Exported {} -> {}",
                    action.label(),
                    out_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("output")
                )));
            }
            Err(err) => {
                toast_status.set(SharedString::from(format!("Export failed: {err}")));
            }
        }
    };

    let cx_for_open_note = panel_cx;
    let open_note_item = move |item: NoteSummaryItem| {
        home_open.set(false);
        hex_mode.set(false);
        let existing_id = wb.with(|w| {
            w.tabs.iter().find_map(|t| match &t.kind {
                TabKind::BufferNote { note_id, .. } if *note_id == item.id => Some(t.id),
                _ => None,
            })
        });
        if let Some(tid) = existing_id {
            activate_tab_in_context(&cx_for_open_note, tid);
        } else {
            wb.update(|w| {
                w.open_tab(
                    item.title.clone(),
                    item.language.clone(),
                    item.content.clone(),
                    TabKind::BufferNote {
                        note_id: item.id.clone(),
                        global: item.scope_label == "Global",
                    },
                    false,
                );
            });
            sync_active_tab_into_signals(&cx_for_open_note);
        }
        toast_status.set(SharedString::from(format!(
            "Opened Buffer Note: {}",
            item.title
        )));
    };

    let services_for_drop = services;
    let cx_for_drop = panel_cx;
    let open_folder_in_sidebar = move |dir: PathBuf| {
        let folder_name = services_for_drop.with_mut(|mut s| s.open_workspace_folder(dir));
        expanded_dirs.set(HashSet::new());
        workspace_root_rev.update(|r| *r += 1);
        workspace_trusted.set(services_for_drop.with(|s| s.is_workspace_trusted()));
        typst_bib_entries.set(services_for_drop.with(|s| s.collect_workspace_bib_entries()));
        refresh_review_and_snapshots();
        active_panel.set(Some(SidePanel::Explorer));
        last_active_panel.set(SidePanel::Explorer);
        toast_status.set(SharedString::from(format!("Opened folder: {folder_name}")));
    };

    let open_local_path = move |path: PathBuf| -> bool {
        if path.is_dir() {
            open_folder_in_sidebar(path);
            return true;
        }
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_owned();
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.len() > MAX_DROPPED_FILE_BYTES
        {
            toast_status.set(SharedString::from(format!(
                "Skipped large file (> 50 MiB): {title}"
            )));
            return false;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            toast_status.set(SharedString::from(format!("Could not read file: {title}")));
            return false;
        };
        let doc_dir = wb
            .with_untracked(|w| {
                w.active_tab().and_then(|t| match &t.kind {
                    TabKind::File { path: Some(p) } => {
                        std::path::Path::new(p).parent().map(PathBuf::from)
                    }
                    _ => None,
                })
            })
            .unwrap_or_else(|| services_for_drop.with(|s| s.workspace_root.clone()));
        let active_is_typst = active_lang.get_untracked().as_str() == "typst";
        let kind = classify_dropped_file(&path, &bytes);
        match kind {
            DroppedFileKind::TypstImageAsset => {
                if active_is_typst {
                    let snippet = format_typst_dropped_asset(&path, &doc_dir, false);
                    insert_snippet_at_caret(snippet, "Inserted Typst image asset");
                    return true;
                }
                let root = services_for_drop.with(|s| s.workspace_root.clone());
                if let Some(info) = AssetPreviewInfo::from_path(&path, Some(&root)) {
                    home_open.set(false);
                    hex_mode.set(false);
                    active_asset_preview.set(Some(info));
                    toast_status.set(SharedString::from(format!("Previewing image: {title}")));
                    return true;
                }
                false
            }
            DroppedFileKind::UnsupportedBinary => {
                if active_is_typst && is_previewable_asset_path(&path) {
                    let snippet = format_typst_dropped_asset(&path, &doc_dir, false);
                    insert_snippet_at_caret(snippet, "Inserted Typst asset reference");
                    return true;
                }
                if is_previewable_asset_path(&path) {
                    let root = services_for_drop.with(|s| s.workspace_root.clone());
                    if let Some(info) = AssetPreviewInfo::from_path(&path, Some(&root)) {
                        home_open.set(false);
                        hex_mode.set(false);
                        active_asset_preview.set(Some(info));
                        toast_status.set(SharedString::from(format!("Previewing asset: {title}")));
                        return true;
                    }
                }
                toast_status.set(SharedString::from(format!(
                    "Skipped unsupported binary: {title}"
                )));
                false
            }
            DroppedFileKind::EditableDocument => {
                // Smart Tinymist asset drop into an open `.typ` buffer for data/bibliography/wasm files.
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if active_is_typst
                    && matches!(
                        ext.as_str(),
                        "bib" | "csv" | "json" | "toml" | "yaml" | "yml" | "xml" | "cbor" | "wasm"
                    )
                {
                    let snippet = format_typst_dropped_asset(&path, &doc_dir, false);
                    insert_snippet_at_caret(snippet, "Inserted Typst data/asset import");
                    return true;
                }
                active_asset_preview.set(None);
                let path_str = path.to_string_lossy().into_owned();
                let existing = wb.with_untracked(|w| {
                    w.tabs.iter().find_map(|t| match &t.kind {
                        TabKind::File { path: Some(p) } if *p == path_str => Some(t.id),
                        _ => None,
                    })
                });
                home_open.set(false);
                hex_mode.set(false);
                if let Some(tid) = existing {
                    activate_tab_in_context(&cx_for_drop, tid);
                    toast_status.set(SharedString::from(format!("Focused {title}")));
                    return true;
                }
                let decoded = decode_bytes(&bytes).text;
                let lang = ecclesia_editor::detect_language(Some(&title), &decoded)
                    .unwrap_or("text")
                    .to_owned();
                ensure_pygments_highlighter(&lang);
                let is_typst = is_typst_document(&lang, &title);
                let is_md = is_markdown_document(&lang, &title, false);
                flush_live_buffer_to_workbench(&cx_for_drop);
                wb.update(|w| {
                    w.open_tab(
                        title.clone(),
                        lang,
                        decoded,
                        TabKind::File {
                            path: Some(path_str),
                        },
                        is_typst,
                    );
                    if is_typst {
                        w.set_tile_layout(TileLayout::Vertical);
                    }
                });
                if is_md {
                    md_mode.set(MarkdownViewMode::Split);
                }
                sync_active_tab_into_signals(&cx_for_drop);
                if is_typst
                    || (is_md && services_for_drop.with(|s| s.user_settings.markdown_auto_preview))
                {
                    open_preview_for_active_tab();
                }
                toast_status.set(SharedString::from(format!("Opened {title}")));
                true
            }
        }
    };

    let run_inline_format = move |kind: InlineFormatKind, status: &'static str| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            let src = api.value();
            let sels: Vec<EditRange> = api
                .selections()
                .into_iter()
                .map(|s| {
                    let (a, b) = if s.anchor <= s.head {
                        (s.anchor, s.head)
                    } else {
                        (s.head, s.anchor)
                    };
                    EditRange::new(
                        EditPosition::new(a.line, a.column),
                        EditPosition::new(b.line, b.column),
                    )
                })
                .collect();
            let plan = toggle_inline_wrap(&src, &sels, kind);
            if !plan.edits.is_empty() || !plan.selections.is_empty() {
                apply_typst_edit_plan(plan, status);
            }
        }
    };

    let run_paste_clipboard_image = move || {
        let on_paste_dir = services.with(|s| s.user_settings.typst_on_paste_dir.clone());
        let workspace_root = services.with(|s| s.workspace_root.clone());
        let doc_path = wb.with_untracked(|w| {
            w.active_tab().and_then(|t| match &t.kind {
                TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                _ => None,
            })
        });
        let doc_dir = doc_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map_or_else(|| workspace_root.clone(), PathBuf::from);
        spawn(async move {
            let png_bytes = match nsh_core::prelude::clipboard_image().await {
                Some(img) => {
                    decode_clipboard_image_data_uri(&img.url).or_else(read_clipboard_image_png)
                }
                None => blocking(read_clipboard_image_png).await.ok().flatten(),
            };
            let Some(bytes) = png_bytes else {
                toast_status.set(SharedString::from("No image found on clipboard"));
                return;
            };
            match save_clipboard_png_to_assets(
                &workspace_root,
                doc_path.as_deref().and_then(std::path::Path::parent),
                &on_paste_dir,
                &bytes,
            ) {
                Ok((saved_path, _rel)) => {
                    let snippet = format_typst_dropped_asset(&saved_path, &doc_dir, false);
                    insert_snippet_at_caret(snippet, "Pasted image from clipboard");
                }
                Err(err) => {
                    toast_status.set(SharedString::from(format!(
                        "Clipboard image save failed: {err}"
                    )));
                }
            }
        });
    };

    let run_go_to_definition_at = move |line: u32, col: u32| {
        let lsp_opt = services.with(|s| s.tinymist_lsp_handle());
        let inproc_opt = active_tab_id
            .get_untracked()
            .and_then(|tid| services.with(|s| s.get_in_process_typst_for_tab(tid.0)));
        if lsp_opt.is_none() && inproc_opt.is_none() {
            toast_status.set(SharedString::from(
                "No Typst engine available for Go to Definition",
            ));
            return;
        }
        let active_uri = lsp_opt.as_ref().map(|(_, u)| u.clone()).unwrap_or_default();
        spawn(async move {
            let loc = blocking(move || {
                if let Some((lsp, uri)) = lsp_opt
                    && let Some(found) = ShellServices::query_lsp_definition(&lsp, &uri, line, col)
                {
                    return Some(found);
                }
                inproc_opt.and_then(|sess| sess.ide_definition(line, col))
            })
            .await
            .ok()
            .flatten();
            let Some(loc) = loc else {
                toast_status.set(SharedString::from("No definition found at cursor"));
                return;
            };
            if !active_uri.is_empty()
                && loc.uri != active_uri
                && let Some(target_path) = parse_file_uri(&loc.uri)
            {
                let _ = open_local_path(target_path);
            }
            jump_to_line_col(loc.start_line, loc.start_col);
        });
    };

    let run_code_actions_at = move |range: EditorRange, x: f32, y: f32| {
        let Some((lsp, uri)) = services.with(|s| s.tinymist_lsp_handle()) else {
            toast_status.set(SharedString::from(
                "Tinymist LSP not running for Code Actions",
            ));
            return;
        };
        spawn(async move {
            let actions = blocking(move || {
                ShellServices::query_lsp_code_actions(
                    &lsp,
                    &uri,
                    range.start.line,
                    range.start.column,
                    range.end.line,
                    range.end.column,
                )
            })
            .await
            .unwrap_or_default();
            if actions.is_empty() {
                toast_status.set(SharedString::from("No code actions available here"));
            } else {
                code_actions_state.set(CodeActionsState {
                    open: true,
                    x,
                    y,
                    actions,
                    selected_index: 0,
                });
            }
        });
    };

    let services_dispatch = services;
    let cx_dispatch = panel_cx;
    let dispatch = move |cmd: CommandId| match cmd {
        CommandId::ToggleQuickCommands => {
            quick_query.set(String::new());
            quick_open.update(|v| *v = !*v);
        }
        CommandId::ToggleSidePanel => {
            active_panel.update(|p| {
                if let Some(current) = *p {
                    last_active_panel.set(current);
                    *p = None;
                } else {
                    *p = Some(last_active_panel.get_untracked());
                }
            });
        }
        CommandId::TogglePanelFloating => {
            wb.update(|w| {
                w.panel_behavior = match w.panel_behavior {
                    PanelBehavior::Docked => PanelBehavior::Floating,
                    PanelBehavior::Floating => PanelBehavior::Docked,
                };
            });
        }
        CommandId::ToggleAppearance => {
            dark_mode.update(|d| *d = !*d);
            apply_current_theme();
        }
        CommandId::CycleThemeFamily => {
            family_idx.update(|i| *i = (*i + 1) % FAMILIES.len());
            apply_current_theme();
            let name = FAMILIES[family_idx.get_untracked() % FAMILIES.len()].label;
            toast_status.set(SharedString::from(format!("Theme: {name}")));
        }
        CommandId::ToggleWordCountSummary => {
            summary_open.update(|s| *s = !*s);
        }
        CommandId::ToggleBreakMode => {
            break_mode.update(|b| *b = !*b);
        }
        CommandId::ToggleOfflineMode => {
            let next = !offline_mode.get_untracked();
            offline_mode.set(next);
            services_dispatch.with(|s| {
                s.net_gate.set_mode(if next {
                    NetworkMode::Offline
                } else {
                    NetworkMode::Online
                });
            });
            toast_status.set(SharedString::from(if next {
                "Air-Gapped Offline Mode enabled"
            } else {
                "Local-First Mode active"
            }));
        }
        CommandId::ToggleStartPage => {
            home_open.update(|h| *h = !*h);
        }
        CommandId::ToggleTerminalDrawer => {
            terminal_open.update(|t| *t = !*t);
        }
        CommandId::CycleInputProfile => {
            let next = match input_profile.get_untracked() {
                InputProfile::StandardVsCode => InputProfile::VimLazyVim,
                InputProfile::VimLazyVim => InputProfile::Hybrid,
                InputProfile::Hybrid => InputProfile::StandardVsCode,
            };
            input_profile.set(next);
            toast_status.set(SharedString::from(format!("Input Mode: {next:?}")));
        }
        CommandId::CycleTileLayout => {
            wb.update(|w| {
                let current = w
                    .current_workspace()
                    .map(|ws| ws.tile_layout)
                    .unwrap_or_default();
                w.set_tile_layout(current.next());
            });
        }
        CommandId::Untile => {
            wb.update(|w| w.set_tile_layout(TileLayout::Single));
            if let Some(pid) = preview_area.with_untracked(|p| p.active_source_id) {
                close_preview_tab(pid);
            }
            toast_status.set(SharedString::from("Untiled to single pane"));
        }
        CommandId::SaveActiveFile => {
            flush_live_buffer_to_workbench(&cx_dispatch);
            let active_info = wb.with(|w| {
                w.active_tab()
                    .map(|t| (t.id, t.kind.clone(), t.content.clone()))
            });
            match active_info {
                Some((tid, TabKind::File { path: Some(path) }, content)) => {
                    let path_ref = std::path::Path::new(&path);
                    match write_file_atomically(path_ref, content.as_bytes()) {
                        Ok(()) => {
                            wb.update(|w| {
                                if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tid) {
                                    t.dirty = false;
                                }
                            });
                            toast_status.set(SharedString::from(format!(
                                "Saved {}",
                                path_ref
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("file")
                            )));
                        }
                        Err(err) => {
                            toast_status.set(SharedString::from(format!("Save failed: {err}")));
                        }
                    }
                }
                Some((_, TabKind::BufferNote { .. }, _)) => {
                    toast_status.set(SharedString::from("Buffer Note is auto-saved"));
                }
                Some(_) => {
                    toast_status.set(SharedString::from("Untitled buffer has no disk path yet"));
                }
                None => {}
            }
        }
        CommandId::OpenFileFromDisk => {
            toast_status.set(SharedString::from("Opening file dialog..."));
            spawn(async move {
                if let Ok(Some(paths)) =
                    pick_paths(nsh_core::file_dialog::OpenDialog::default()).await
                {
                    let mut opened_count = 0_usize;
                    for path in paths {
                        if open_local_path(path) {
                            opened_count += 1;
                        }
                    }
                    if opened_count > 1 {
                        toast_status
                            .set(SharedString::from(format!("Opened {opened_count} file(s)")));
                    }
                }
            });
        }
        CommandId::OpenFolderFromDisk => {
            toast_status.set(SharedString::from("Opening folder dialog..."));
            spawn(async move {
                if let Ok(Some(paths)) =
                    pick_paths(nsh_core::file_dialog::OpenDialog::folders()).await
                    && let Some(dir) = paths.into_iter().next()
                {
                    open_folder_in_sidebar(dir);
                }
            });
        }
        CommandId::NextTab => {
            let next_id = wb.with_untracked(|w| {
                let tabs = w.workspace_tabs(w.active_workspace);
                if tabs.len() < 2 {
                    return None;
                }
                let cur_id = w.active_tab().map(|t| t.id);
                let pos = tabs.iter().position(|t| Some(t.id) == cur_id).unwrap_or(0);
                Some(tabs[(pos + 1) % tabs.len()].id)
            });
            if let Some(tid) = next_id {
                home_open.set(false);
                activate_tab_in_context(&cx_dispatch, tid);
            }
        }
        CommandId::PreviousTab => {
            let prev_id = wb.with_untracked(|w| {
                let tabs = w.workspace_tabs(w.active_workspace);
                if tabs.len() < 2 {
                    return None;
                }
                let cur_id = w.active_tab().map(|t| t.id);
                let pos = tabs.iter().position(|t| Some(t.id) == cur_id).unwrap_or(0);
                let prev = if pos == 0 { tabs.len() - 1 } else { pos - 1 };
                Some(tabs[prev].id)
            });
            if let Some(tid) = prev_id {
                home_open.set(false);
                activate_tab_in_context(&cx_dispatch, tid);
            }
        }
        CommandId::CycleStackDisplayMode => {
            wb.update(|w| {
                w.stack_display_mode = match w.stack_display_mode {
                    StackDisplayMode::TwoLevel => StackDisplayMode::Accordion,
                    StackDisplayMode::Accordion => StackDisplayMode::Compact,
                    StackDisplayMode::Compact => StackDisplayMode::TwoLevel,
                };
            });
        }
        CommandId::ToggleTabVisualStyle => {
            wb.update(|w| {
                w.tab_style = match w.tab_style {
                    TabVisualStyle::Vivaldi => TabVisualStyle::Chrome,
                    TabVisualStyle::Chrome => TabVisualStyle::Vivaldi,
                };
            });
        }
        CommandId::NewBufferNote => {
            home_open.set(false);
            hex_mode.set(false);
            let n = wb.with(|w| w.tabs.len()) + 1;
            let title = format!("Note {n}");
            let body = format!(
                "# {title}\n\nPersistent scratch note — saved automatically with zero nagging.\n"
            );
            let note_id = services_dispatch
                .with_mut(|mut s| s.create_persistent_note(&title, &body))
                .map_or_else(|| format!("mem-note-{n}"), |item| item.id);
            notes_revision.update(|r| *r += 1);
            flush_live_buffer_to_workbench(&cx_dispatch);
            wb.update(|w| {
                w.open_tab(
                    title.clone(),
                    "markdown",
                    body.clone(),
                    TabKind::BufferNote {
                        note_id,
                        global: true,
                    },
                    false,
                );
            });
            sync_active_tab_into_signals(&cx_dispatch);
            if services_dispatch.with(|s| s.user_settings.markdown_auto_preview) {
                open_preview_for_active_tab();
            }
            toast_status.set(SharedString::from(format!("Created Buffer Note: {title}")));
        }
        CommandId::NewWorkspace => {
            wb.update(|w| {
                let n = w.workspaces.len() + 1;
                let color = next_workspace_color(n);
                w.create_workspace(format!("Workspace {n}"), color);
            });
            sync_active_tab_into_signals(&cx_dispatch);
            ws_popover_open.set(false);
            toast_status.set(SharedString::from("Created new Workspace"));
        }
        CommandId::HibernateWorkspaces => {
            let mut slept = 0;
            wb.update(|w| slept = w.hibernate_background_workspaces());
            toast_status.set(SharedString::from(format!(
                "Hibernated {slept} background tab(s)"
            )));
        }
        CommandId::AutoStackByLanguage => {
            let mut created = 0;
            wb.update(|w| created = w.stack_active_workspace_by_language());
            toast_status.set(SharedString::from(format!(
                "Created {created} language stack(s)"
            )));
        }
        CommandId::RestoreLastClosed => {
            let mut restored = false;
            wb.update(|w| restored = w.restore_last_closed());
            if restored {
                sync_active_tab_into_signals(&cx_dispatch);
                toast_status.set(SharedString::from("Restored last closed tab/stack"));
            }
        }
        CommandId::CloseActiveTab => {
            if let Some(tid) = wb.with(|w| w.active_tab().map(|t| t.id)) {
                close_preview_tab(tid);
                wb.update(|w| {
                    w.close_tab(tid);
                });
                sync_active_tab_into_signals(&cx_dispatch);
            }
        }
        CommandId::TogglePinActiveTab => {
            if let Some(tid) = wb.with(|w| w.active_tab().map(|t| t.id)) {
                wb.update(|w| w.toggle_pin(tid));
            }
        }
        CommandId::CloneActiveTab => {
            if let Some(tid) = wb.with(|w| w.active_tab().map(|t| t.id)) {
                wb.update(|w| {
                    w.clone_tab(tid);
                });
                sync_active_tab_into_signals(&cx_dispatch);
            }
        }
        CommandId::CycleMruTab => {
            wb.update(|w| {
                w.cycle_mru_tab();
            });
            sync_active_tab_into_signals(&cx_dispatch);
        }
        CommandId::SaveSessionSnapshot => {
            wb.update(|w| {
                let idx = w.saved_sessions.len() + 1;
                w.save_session(format!("Session Snapshot {idx}"), "Local Session");
            });
            toast_status.set(SharedString::from("Saved Session Snapshot"));
        }
        CommandId::OpenRustSample => {
            home_open.set(false);
            hex_mode.set(false);
            let existing = wb.with(|w| w.tabs.iter().find(|t| t.title == "main.rs").map(|t| t.id));
            if let Some(id) = existing {
                activate_tab_in_context(&cx_dispatch, id);
            } else {
                wb.update(|w| {
                    w.open_tab(
                        "main.rs",
                        "rust",
                        RUST_SAMPLE,
                        TabKind::File { path: None },
                        false,
                    );
                });
                sync_active_tab_into_signals(&cx_dispatch);
            }
        }
        CommandId::OpenTypstSample => {
            home_open.set(false);
            hex_mode.set(false);
            let existing =
                wb.with(|w| w.tabs.iter().find(|t| t.title == "paper.typ").map(|t| t.id));
            if let Some(id) = existing {
                activate_tab_in_context(&cx_dispatch, id);
            } else {
                wb.update(|w| {
                    w.open_tab(
                        "paper.typ",
                        "typst",
                        TYPST_SAMPLE,
                        TabKind::File { path: None },
                        true,
                    );
                });
                sync_active_tab_into_signals(&cx_dispatch);
            }
            wb.update(|w| w.set_tile_layout(TileLayout::Vertical));
            open_preview_for_active_tab();
            toast_status.set(SharedString::from("Typst paper.typ + Live Preview tiled"));
        }
        CommandId::OpenMarkdownSample => {
            home_open.set(false);
            hex_mode.set(false);
            let existing = wb.with(|w| w.tabs.iter().find(|t| t.title == "guide.md").map(|t| t.id));
            if let Some(id) = existing {
                activate_tab_in_context(&cx_dispatch, id);
            } else {
                wb.update(|w| {
                    w.open_tab(
                        "guide.md",
                        "markdown",
                        MARKDOWN_SAMPLE,
                        TabKind::File { path: None },
                        false,
                    );
                });
                sync_active_tab_into_signals(&cx_dispatch);
            }
            md_mode.set(MarkdownViewMode::Split);
            open_preview_for_active_tab();
            toast_status.set(SharedString::from(
                "Opened Markdown guide with NSH TextView live preview",
            ));
        }
        CommandId::OpenPreviewToSide => {
            open_preview_for_active_tab();
        }
        CommandId::CloseActivePreviewTab => {
            if let Some(pid) = preview_area.with_untracked(|p| p.active_source_id) {
                close_preview_tab(pid);
                toast_status.set(SharedString::from("Closed preview tab"));
            }
        }
        CommandId::CycleMarkdownViewMode => {
            if !preview_area.with_untracked(|p| p.is_open()) {
                open_preview_for_active_tab();
            }
            md_mode.update(|m| *m = m.next());
            toast_status.set(SharedString::from(md_mode.get_untracked().label()));
        }
        CommandId::ToggleSettingsModal => {
            let will_open = !settings_open.get_untracked();
            settings_open.set(will_open);
            if will_open {
                sync_typst_toolchain_state();
            }
        }
        CommandId::CompileTypstNow => {
            wb.update(|w| w.set_tile_layout(TileLayout::Vertical));
            open_preview_for_active_tab();
        }
        CommandId::ToggleTypstPreviewDarkMode => {
            let next = !typst_preview_dark.get_untracked();
            typst_preview_dark.set(next);
            services_dispatch.with_mut(|mut s| {
                s.save_typst_preview_dark_mode(next);
                s.set_all_typst_watches_dark_mode(next);
            });
            if next {
                typst_live.update(TypstLiveState::ensure_dark_uris);
                preview_area.update(|p| {
                    for st in p.typst_states.values_mut() {
                        st.ensure_dark_uris();
                    }
                });
            }
            toast_status.set(SharedString::from(if next {
                "Typst output preview: Dark Mode"
            } else {
                "Typst output preview: Light Mode"
            }));
        }
        CommandId::ToggleTypstAssist => {
            let currently_open = typst_assist.with_untracked(|a| a.open);
            if currently_open {
                typst_assist.update(|a| a.open = false);
            } else {
                open_or_refresh_typst_assist(true);
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.show_completions();
                }
            }
        }
        CommandId::FormatTypstDocument => {
            let lang = active_lang.get_untracked();
            if lang.as_str() == "json" {
                apply_selection_or_buffer_result(
                    |s| format_json(s, 2).map_err(|_| "Input is not valid JSON"),
                    "Formatted JSON",
                );
            } else {
                let src = buffer_text.get_untracked();
                match services_dispatch.with_mut(|mut s| s.format_typst_source(&src)) {
                    Ok(formatted) => {
                        apply_buffer_edit(formatted, "Formatted Typst document (typstyle)")
                    }
                    Err(msg) => toast_status.set(SharedString::from(msg)),
                }
            }
        }
        CommandId::ToggleTypstPinMain => {
            let title = wb.with_untracked(|w| {
                w.active_tab()
                    .map_or_else(|| "paper.typ".to_owned(), |t| t.title.clone())
            });
            let pinned = services_dispatch.with_mut(|mut s| s.toggle_pin_main(&title));
            typst_pinned_main.set(pinned.clone());
            toast_status.set(SharedString::from(match pinned {
                Some(name) => format!("Pinned main Typst file: {name}"),
                None => "Unpinned main Typst file".to_owned(),
            }));
        }
        CommandId::ExportTypstPdf => handle_typst_export(TypstExportAction::Pdf17),
        CommandId::ExportTypstSvg => handle_typst_export(TypstExportAction::Svg),
        CommandId::ExportTypstPng => handle_typst_export(TypstExportAction::Png),
        CommandId::ExportTypstHtml => handle_typst_export(TypstExportAction::Html),
        CommandId::ClearTypstCache => {
            typst_watch_rev.set(0);
            match services_dispatch.with_mut(|mut s| s.clear_typst_cache()) {
                Ok(()) => {
                    typst_live.update(|st| st.watch_active = false);
                    preview_area.update(|p| {
                        for st in p.typst_states.values_mut() {
                            st.watch_active = false;
                        }
                    });
                    toast_status.set(SharedString::from("Cleared Tinymist compiler cache"));
                    if active_lang.get_untracked().as_str() == "typst" {
                        trigger_typst_compile();
                    }
                }
                Err(err) => {
                    toast_status.set(SharedString::from(format!("Cache clear failed: {err}")))
                }
            }
        }
        CommandId::IncreaseTypstIconSize => {
            let next = typst_icon_size_px
                .get_untracked()
                .saturating_add(settings::TYPST_ICON_SIZE_STEP);
            let saved = services_dispatch.with_mut(|mut s| s.save_typst_icon_size(next));
            typst_icon_size_px.set(saved);
            toast_status.set(SharedString::from(format!("Typst icon size: {saved}px")));
        }
        CommandId::DecreaseTypstIconSize => {
            let next = typst_icon_size_px
                .get_untracked()
                .saturating_sub(settings::TYPST_ICON_SIZE_STEP);
            let saved = services_dispatch.with_mut(|mut s| s.save_typst_icon_size(next));
            typst_icon_size_px.set(saved);
            toast_status.set(SharedString::from(format!("Typst icon size: {saved}px")));
        }
        CommandId::ResetTypstIconSize => {
            let saved = services_dispatch
                .with_mut(|mut s| s.save_typst_icon_size(settings::TYPST_ICON_SIZE_DEFAULT));
            typst_icon_size_px.set(saved);
            toast_status.set(SharedString::from(format!(
                "Typst icon size reset: {saved}px"
            )));
        }
        CommandId::TypstPreviewZoomIn => {
            let mut target_pct = 100.0_f32;
            let mut target_pt = 13.0_f32;
            smooth_zoom.update(|z| {
                z.nudge_preview_zoom(15.0);
                z.nudge_editor_zoom(1.5);
                target_pct = z.target_preview_pct;
                target_pt = z.target_font_pt;
            });
            pump_smooth_zoom();
            toast_status.set(SharedString::from(format!(
                "Zoom: {:.0}% ({:.1}pt)",
                target_pct, target_pt
            )));
        }
        CommandId::TypstPreviewZoomOut => {
            let mut target_pct = 100.0_f32;
            let mut target_pt = 13.0_f32;
            smooth_zoom.update(|z| {
                z.nudge_preview_zoom(-15.0);
                z.nudge_editor_zoom(-1.5);
                target_pct = z.target_preview_pct;
                target_pt = z.target_font_pt;
            });
            pump_smooth_zoom();
            toast_status.set(SharedString::from(format!(
                "Zoom: {:.0}% ({:.1}pt)",
                target_pct, target_pt
            )));
        }
        CommandId::TypstPreviewZoomReset => {
            smooth_zoom.update(|z| {
                z.reset_preview_zoom();
                z.reset_editor_zoom();
            });
            pump_smooth_zoom();
            toast_status.set(SharedString::from("Zoom reset: 100% (13.0pt)"));
        }
        CommandId::OpenPythonSample => {
            home_open.set(false);
            hex_mode.set(false);
            let existing =
                wb.with(|w| w.tabs.iter().find(|t| t.title == "script.py").map(|t| t.id));
            if let Some(id) = existing {
                activate_tab_in_context(&cx_dispatch, id);
            } else {
                wb.update(|w| {
                    w.open_tab(
                        "script.py",
                        "python",
                        PYTHON_SAMPLE,
                        TabKind::File { path: None },
                        false,
                    );
                });
                sync_active_tab_into_signals(&cx_dispatch);
            }
        }
        CommandId::OpenOilDirectory => {
            home_open.set(false);
            hex_mode.set(false);
            let listing = services_dispatch
                .with(|s| s.list_workspace_files())
                .into_iter()
                .enumerate()
                .map(|(i, (name, _, dir))| {
                    let suffix = if dir { "/" } else { "" };
                    format!("/{:03} {name}{suffix}", i + 1)
                })
                .collect::<Vec<_>>()
                .join("\n");
            let content = format!("# oil.nvim editable directory buffer\n{listing}\n");
            flush_live_buffer_to_workbench(&cx_dispatch);
            wb.update(|w| {
                w.open_tab(
                    "oil://workspace",
                    "text",
                    content.clone(),
                    TabKind::DirectoryBuffer {
                        dir_path: ".".to_owned(),
                    },
                    false,
                );
            });
            sync_active_tab_into_signals(&cx_dispatch);
            toast_status.set(SharedString::from(
                "Opened oil.nvim editable directory buffer",
            ));
        }
        CommandId::SortLinesAscending => {
            apply_selection_or_buffer(
                |s| sort_lines(s, SortKind::Natural, SortOrder::Ascending),
                "Sorted lines ascending",
            );
        }
        CommandId::SortLinesDescending => {
            apply_selection_or_buffer(
                |s| sort_lines(s, SortKind::Natural, SortOrder::Descending),
                "Sorted lines descending",
            );
        }
        CommandId::SortLinesNumeric => {
            apply_selection_or_buffer(
                |s| sort_lines(s, SortKind::Integer, SortOrder::Ascending),
                "Sorted lines numerically",
            );
        }
        CommandId::DeduplicateLines => {
            apply_selection_or_buffer(
                |s| remove_duplicate_lines(s, DuplicateMode::AllPreservingOrder),
                "Removed duplicate lines",
            );
        }
        CommandId::RemoveEmptyLines => {
            apply_selection_or_buffer(
                |s| remove_empty_lines(s, EmptyMode::WhitespaceOnly),
                "Removed empty lines",
            );
        }
        CommandId::ReverseLines => {
            apply_selection_or_buffer(reverse_lines, "Reversed line order");
        }
        CommandId::JoinLines => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let sel = api.selected_text();
                if sel.is_empty() {
                    api.run(EditorCommand::JoinLines);
                    let updated = api.value();
                    on_editor_text_changed(updated, "Joined lines");
                    return;
                }
            }
            apply_selection_or_buffer(|s| join_lines(s, " "), "Joined lines");
        }
        CommandId::WrapLines80 => {
            apply_selection_or_buffer(
                |s| split_lines_at_width(s, 80),
                "Wrapped lines at 80 columns",
            );
        }
        CommandId::TrimTrailingWhitespace => {
            apply_selection_or_buffer(
                |s| trim_whitespace(s, TrimSide::Trailing),
                "Trimmed trailing whitespace",
            );
        }
        CommandId::CollapseWhitespace => {
            apply_selection_or_buffer(collapse_whitespace, "Collapsed extra whitespace");
        }
        CommandId::NumberLines => {
            apply_selection_or_buffer(number_lines, "Numbered lines");
        }
        CommandId::ToggleBulletLines => {
            apply_selection_or_buffer(toggle_bullet_lines, "Toggled bullet list");
        }
        CommandId::ToggleQuoteLines => {
            apply_selection_or_buffer(toggle_quote_lines, "Toggled blockquote");
        }
        CommandId::SmartQuotes => {
            apply_selection_or_buffer(smart_quotes, "Converted to smart curly quotes");
        }
        CommandId::StraightenQuotes => {
            apply_selection_or_buffer(straighten_quotes, "Straightened quotes");
        }
        CommandId::SlugifyText => {
            apply_selection_or_buffer(slugify, "Converted to URL slug");
        }
        CommandId::TransformTitleCase => {
            apply_selection_or_buffer(smart_title_case, "Converted to Title Case");
        }
        CommandId::TransformUppercase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Upper),
                "Converted to UPPERCASE",
            );
        }
        CommandId::TransformLowercase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Lower),
                "Converted to lowercase",
            );
        }
        CommandId::TransformSentenceCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Sentence),
                "Converted to Sentence case",
            );
        }
        CommandId::TransformCamelCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Camel),
                "Converted to camelCase",
            );
        }
        CommandId::TransformPascalCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Pascal),
                "Converted to PascalCase",
            );
        }
        CommandId::TransformSnakeCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Snake),
                "Converted to snake_case",
            );
        }
        CommandId::TransformKebabCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Kebab),
                "Converted to kebab-case",
            );
        }
        CommandId::TransformConstantCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::ScreamingSnake),
                "Converted to CONSTANT_CASE",
            );
        }
        CommandId::TransformInvertCase => {
            apply_selection_or_buffer(
                |s| transform_case(s, CaseKind::Invert),
                "Inverted character case",
            );
        }
        CommandId::FormatJsonBuffer => {
            apply_selection_or_buffer_result(
                |s| format_json(s, 2).map_err(|_| "Input is not valid JSON"),
                "Formatted JSON",
            );
        }
        CommandId::MinifyJsonBuffer => {
            apply_selection_or_buffer_result(
                |s| minify_json(s).map_err(|_| "Input is not valid JSON"),
                "Minified JSON",
            );
        }
        CommandId::Base64EncodeText => {
            apply_selection_or_buffer(
                |s| base64_encode(s.as_bytes(), Base64Variant::Standard),
                "Base64-encoded text",
            );
        }
        CommandId::Base64DecodeText => {
            apply_selection_or_buffer_result(
                |s| {
                    base64_decode(s.trim(), Base64Variant::Standard)
                        .ok()
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .ok_or("Input is not valid UTF-8 Base64")
                },
                "Base64-decoded text",
            );
        }
        CommandId::UrlEncodeText => {
            apply_selection_or_buffer(url_encode, "URL-encoded text");
        }
        CommandId::UrlDecodeText => {
            apply_selection_or_buffer_result(
                |s| url_decode(s).map_err(|_| "Input is not valid URL encoding"),
                "URL-decoded text",
            );
        }
        CommandId::HtmlEscapeText => {
            apply_selection_or_buffer(html_escape, "HTML-escaped text");
        }
        CommandId::HtmlUnescapeText => {
            apply_selection_or_buffer(html_unescape, "HTML-unescaped text");
        }
        CommandId::Sha256HashText => {
            apply_selection_or_buffer(
                |s| compute_hash(s.as_bytes(), HashAlgo::Sha256),
                "Computed SHA-256 hash",
            );
        }
        CommandId::ToggleWordWrap => {
            let next = !word_wrap.get_untracked();
            word_wrap.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Word Wrap: ON (Alt+Z)"
            } else {
                "Word Wrap: OFF (Alt+Z)"
            }));
        }
        CommandId::ToggleRenderWhitespace => {
            let next = !show_whitespaces.get_untracked();
            show_whitespaces.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Render Whitespace: ON"
            } else {
                "Render Whitespace: OFF"
            }));
        }
        CommandId::ToggleLineNumbers => {
            let next = !show_line_numbers.get_untracked();
            show_line_numbers.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Line Numbers: ON"
            } else {
                "Line Numbers: OFF"
            }));
        }
        CommandId::ToggleSpellCheck => {
            let next = !spell_check_enabled.get_untracked();
            spell_check_enabled.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Offline Spell Check: ON (F7)"
            } else {
                "Offline Spell Check: OFF (F7)"
            }));
        }
        CommandId::NextSpellIssue => {
            let issues = live_spell_issues.get_untracked();
            if issues.is_empty() {
                toast_status.set(SharedString::from("No spelling issues found"));
            } else {
                let idx = spell_cursor_idx.get_untracked() % issues.len();
                let iss = &issues[idx];
                spell_cursor_idx.set((idx + 1) % issues.len());
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    let start = EditorPosition::new(iss.line, iss.start_col);
                    let end = EditorPosition::new(iss.line, iss.end_col);
                    api.set_selections(vec![EditorSelection::new(start, end)]);
                    api.reveal_position(start, true);
                    api.focus();
                }
                let hint = iss
                    .suggestions
                    .first()
                    .map_or_else(String::new, |s| format!(" (try \"{s}\")"));
                toast_status.set(SharedString::from(format!(
                    "Spell {}/{}: \"{}\"{hint}",
                    idx + 1,
                    issues.len(),
                    iss.word
                )));
            }
        }
        CommandId::NextDiagnostic | CommandId::PrevDiagnostic => {
            let mut diags = build_typst_editor_diagnostics(
                &typst_live.get_untracked(),
                active_lang.get_untracked().as_str(),
            );
            if spell_check_enabled.get_untracked() {
                for iss in live_spell_issues.get_untracked() {
                    let mut d = EditorDiagnostic::default();
                    d.range = EditorRange::new(
                        EditorPosition::new(iss.line, iss.start_col),
                        EditorPosition::new(iss.line, iss.end_col),
                    );
                    d.severity = EditorDiagnosticSeverity::Hint;
                    d.message = SharedString::from(format!("Spelling: \"{}\"", iss.word));
                    d.source = Some(SharedString::from("spellcheck"));
                    diags.push(d);
                }
            }
            if diags.is_empty() {
                toast_status.set(SharedString::from("No problems in active buffer"));
            } else {
                let len = diags.len();
                let cur = diag_cursor_idx.get_untracked();
                let next_idx = if cmd == CommandId::NextDiagnostic {
                    cur % len
                } else {
                    (cur + len.saturating_sub(1)) % len
                };
                let target = &diags[next_idx];
                diag_cursor_idx.set((next_idx + 1) % len);
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.set_selections(vec![EditorSelection::new(
                        target.range.start,
                        target.range.end,
                    )]);
                    api.reveal_position(target.range.start, true);
                    api.focus();
                }
                toast_status.set(SharedString::from(format!(
                    "Problem {}/{}: {}",
                    next_idx + 1,
                    len,
                    target.message
                )));
            }
        }
        CommandId::OpenGoToLine => {
            go_to_line_query.set(String::new());
            go_to_line_open.update(|v| *v = !*v);
        }
        CommandId::OpenContextMenu => {
            if context_menu.with_untracked(|m| m.open) {
                context_menu.update(|m| m.open = false);
            } else {
                let (x, y, pos) = if let Some(api) = editor_ref.api::<EditorApi>() {
                    let pos = api
                        .selections()
                        .last()
                        .map_or_else(EditorPosition::default, |s| s.head);
                    let (cx, cy) = api.caret_bounds().map_or((320.0, 140.0), |b| {
                        (b.page_bounds.origin.x.0, b.page_bounds.origin.y.0 + 20.0)
                    });
                    (cx, cy, pos)
                } else {
                    (320.0, 140.0, EditorPosition::default())
                };
                open_context_menu_at(x, y, pos);
            }
        }
        CommandId::SaveFileAs => {
            flush_live_buffer_to_workbench(&cx_dispatch);
            let default_name = wb.with_untracked(|w| {
                w.active_tab()
                    .map_or_else(|| "Untitled.txt".to_owned(), |t| t.title.clone())
            });
            let content = buffer_text.get_untracked();
            let active_tid = wb.with_untracked(|w| w.active_tab().map(|t| t.id));
            toast_status.set(SharedString::from("Opening Save As dialog..."));
            spawn(async move {
                let dialog = nsh_core::file_dialog::SaveDialog::new().file_name(default_name);
                if let Ok(Some(dest)) = pick_save_path(dialog).await {
                    match write_file_atomically(&dest, content.as_bytes()) {
                        Ok(()) => {
                            let new_title = dest
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("saved.txt")
                                .to_owned();
                            let new_lang =
                                ecclesia_editor::detect_language(Some(&new_title), &content)
                                    .unwrap_or("text")
                                    .to_owned();
                            ensure_pygments_highlighter(&new_lang);
                            if let Some(tid) = active_tid {
                                wb.update(|w| {
                                    if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tid) {
                                        t.title = new_title.clone();
                                        t.language = new_lang.clone();
                                        t.kind = TabKind::File {
                                            path: Some(dest.to_string_lossy().into_owned()),
                                        };
                                        t.dirty = false;
                                    }
                                });
                                active_lang.set(SharedString::from(new_lang));
                                preview_area.update(|p| p.update_title(tid, &new_title));
                            }
                            toast_status.set(SharedString::from(format!("Saved as {new_title}")));
                        }
                        Err(err) => {
                            toast_status.set(SharedString::from(format!("Save As failed: {err}")));
                        }
                    }
                }
            });
        }
        CommandId::SaveAllFiles => {
            flush_live_buffer_to_workbench(&cx_dispatch);
            let targets: Vec<(workbench::TabId, String, String)> = wb.with_untracked(|w| {
                w.tabs
                    .iter()
                    .filter(|t| t.dirty)
                    .filter_map(|t| match &t.kind {
                        TabKind::File { path: Some(p) } => {
                            Some((t.id, p.clone(), t.content.clone()))
                        }
                        _ => None,
                    })
                    .collect()
            });
            let mut saved_ids = Vec::new();
            for (tid, path, content) in targets {
                if write_file_atomically(std::path::Path::new(&path), content.as_bytes()).is_ok() {
                    saved_ids.push(tid);
                }
            }
            if !saved_ids.is_empty() {
                let count = saved_ids.len();
                wb.update(|w| {
                    for tid in saved_ids {
                        if let Some(t) = w.tabs.iter_mut().find(|t| t.id == tid) {
                            t.dirty = false;
                        }
                    }
                });
                toast_status.set(SharedString::from(format!(
                    "Saved {count} modified file(s)"
                )));
            } else {
                toast_status.set(SharedString::from("All disk-backed files are up to date"));
            }
        }
        CommandId::CloseAllTabs => {
            flush_live_buffer_to_workbench(&cx_dispatch);
            let ids: Vec<workbench::TabId> = wb.with_untracked(|w| {
                w.workspace_tabs(w.active_workspace)
                    .into_iter()
                    .filter(|t| !t.pinned)
                    .map(|t| t.id)
                    .collect()
            });
            let closed = ids.len();
            for &tid in &ids {
                close_preview_tab(tid);
            }
            wb.update(|w| {
                for tid in ids {
                    w.close_tab(tid);
                }
            });
            sync_active_tab_into_signals(&cx_dispatch);
            toast_status.set(SharedString::from(format!("Closed {closed} tab(s)")));
        }
        CommandId::FoldAll => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                api.run(EditorCommand::FoldAll);
            }
            toast_status.set(SharedString::from("Folded all regions (Ctrl+K 0)"));
        }
        CommandId::UnfoldAll => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                api.run(EditorCommand::UnfoldAll);
            }
            toast_status.set(SharedString::from("Unfolded all regions (Ctrl+K J)"));
        }
        CommandId::FoldRecursive => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                api.run(EditorCommand::FoldRecursive);
            }
            toast_status.set(SharedString::from("Folded recursively (Ctrl+K [)"));
        }
        CommandId::UnfoldRecursive => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                api.run(EditorCommand::UnfoldRecursive);
            }
            toast_status.set(SharedString::from("Unfolded recursively (Ctrl+K ])"));
        }
        CommandId::CopyFilePath => {
            let path_label = wb.with_untracked(|w| {
                w.active_tab().map_or_else(
                    || "Untitled".to_owned(),
                    |t| match &t.kind {
                        TabKind::File { path: Some(p) } => p.clone(),
                        _ => t.title.clone(),
                    },
                )
            });
            let path_for_clip = path_label.clone();
            spawn(async move {
                let _ = set_clipboard(path_for_clip).await;
            });
            toast_status.set(SharedString::from(format!("Copied path: {path_label}")));
        }
        CommandId::CloseFolder => {
            let fallback = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let name = services_dispatch.with_mut(|mut s| s.open_workspace_folder(fallback));
            expanded_dirs.set(HashSet::new());
            workspace_root_rev.update(|r| *r += 1);
            toast_status.set(SharedString::from(format!("Reset folder to {name}")));
        }
        CommandId::ChangeLanguageMode => {
            const CYCLE_LANGS: &[&str] = &[
                "rust",
                "typst",
                "markdown",
                "python",
                "javascript",
                "typescript",
                "json",
                "toml",
                "text",
            ];
            let cur = active_lang.get_untracked();
            let pos = CYCLE_LANGS
                .iter()
                .position(|&l| l == cur.as_str())
                .map_or(0, |i| (i + 1) % CYCLE_LANGS.len());
            let next_lang = CYCLE_LANGS[pos];
            ensure_pygments_highlighter(next_lang);
            wb.update(|w| {
                if let Some(t) = w.active_tab_mut() {
                    t.language = next_lang.to_owned();
                }
            });
            active_lang.set(SharedString::from(next_lang));
            toast_status.set(SharedString::from(format!("Language mode: {next_lang}")));
        }
        CommandId::NavigateBack => {
            let prev = nav_back.with_untracked(|v| v.last().copied());
            if let Some(target_id) = prev {
                let current_id = active_tab_id.get_untracked();
                nav_back.update(|v| {
                    v.pop();
                });
                if let Some(cid) = current_id {
                    nav_forward.update(|v| v.push(cid));
                }
                if wb.with_untracked(|w| w.tabs.iter().any(|t| t.id == target_id)) {
                    home_open.set(false);
                    activate_tab_in_context(&cx_dispatch, target_id);
                    toast_status.set(SharedString::from("Navigated back"));
                }
            } else {
                toast_status.set(SharedString::from("No earlier tab in history"));
            }
        }
        CommandId::NavigateForward => {
            let next = nav_forward.with_untracked(|v| v.last().copied());
            if let Some(target_id) = next {
                let current_id = active_tab_id.get_untracked();
                nav_forward.update(|v| {
                    v.pop();
                });
                if let Some(cid) = current_id {
                    nav_back.update(|v| v.push(cid));
                }
                if wb.with_untracked(|w| w.tabs.iter().any(|t| t.id == target_id)) {
                    home_open.set(false);
                    activate_tab_in_context(&cx_dispatch, target_id);
                    toast_status.set(SharedString::from("Navigated forward"));
                }
            } else {
                toast_status.set(SharedString::from("No newer tab in history"));
            }
        }
        CommandId::ToggleHexView => {
            hex_mode.update(|h| *h = !*h);
        }
        CommandId::FocusExplorer => active_panel.set(Some(SidePanel::Explorer)),
        CommandId::FocusSearch => active_panel.set(Some(SidePanel::Search)),
        CommandId::FocusOutline => active_panel.set(Some(SidePanel::Outline)),
        CommandId::FocusDiagnostics => active_panel.set(Some(SidePanel::Diagnostics)),
        CommandId::FocusTypstStudio => {
            active_panel.set(Some(SidePanel::TypstStudio));
            sync_typst_toolchain_state();
        }
        CommandId::FocusBufferNotes => active_panel.set(Some(SidePanel::BufferNotes)),
        CommandId::FocusSourceControl => active_panel.set(Some(SidePanel::SourceControl)),
        CommandId::RunChainTypstFocus => {
            home_open.set(false);
            hex_mode.set(false);
            let existing =
                wb.with(|w| w.tabs.iter().find(|t| t.title == "paper.typ").map(|t| t.id));
            if let Some(id) = existing {
                activate_tab_in_context(&cx_dispatch, id);
            }
            wb.update(|w| w.set_tile_layout(TileLayout::Vertical));
            active_panel.set(Some(SidePanel::TypstStudio));
            open_preview_for_active_tab();
            toast_status.set(SharedString::from("Chain: Typst Studio Focus complete"));
        }
        CommandId::RunChainAirGapped => {
            offline_mode.set(true);
            services_dispatch.with(|s| s.net_gate.set_mode(NetworkMode::Offline));
            active_panel.set(None);
            toast_status.set(SharedString::from("Chain: Air-Gapped Deep Work active"));
        }
        CommandId::TypstToggleBold => {
            run_inline_format(InlineFormatKind::Bold, "Toggled bold (*...*)")
        }
        CommandId::TypstToggleItalic => {
            run_inline_format(InlineFormatKind::Italic, "Toggled italic (_..._)")
        }
        CommandId::TypstToggleUnderline => {
            run_inline_format(InlineFormatKind::Underline, "Toggled underline")
        }
        CommandId::TypstToggleHighlight => {
            run_inline_format(InlineFormatKind::Highlight, "Toggled highlight")
        }
        CommandId::TypstToggleStrike => {
            run_inline_format(InlineFormatKind::Strikethrough, "Toggled strikethrough")
        }
        CommandId::TypstToggleSuper => {
            run_inline_format(InlineFormatKind::Superscript, "Toggled superscript")
        }
        CommandId::TypstToggleSub => {
            run_inline_format(InlineFormatKind::Subscript, "Toggled subscript")
        }
        CommandId::TypstToggleInlineCode => {
            run_inline_format(InlineFormatKind::InlineCode, "Toggled inline code")
        }
        CommandId::TypstToggleInlineMath => {
            run_inline_format(InlineFormatKind::InlineMath, "Toggled inline math ($...$)")
        }
        CommandId::TypstHeadingUp | CommandId::TypstHeadingDown => {
            let delta = if cmd == CommandId::TypstHeadingUp {
                1
            } else {
                -1
            };
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let src = api.value();
                let sels: Vec<EditRange> = api
                    .selections()
                    .into_iter()
                    .map(|s| {
                        let (a, b) = if s.anchor <= s.head {
                            (s.anchor, s.head)
                        } else {
                            (s.head, s.anchor)
                        };
                        EditRange::new(
                            EditPosition::new(a.line, a.column),
                            EditPosition::new(b.line, b.column),
                        )
                    })
                    .collect();
                let plan = adjust_heading_level(&src, &sels, delta);
                if !plan.edits.is_empty() {
                    apply_typst_edit_plan(plan, "Adjusted Typst heading level");
                }
            }
        }
        CommandId::TypstCycleList => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let src = api.value();
                let sels: Vec<EditRange> = api
                    .selections()
                    .into_iter()
                    .map(|s| {
                        let (a, b) = if s.anchor <= s.head {
                            (s.anchor, s.head)
                        } else {
                            (s.head, s.anchor)
                        };
                        EditRange::new(
                            EditPosition::new(a.line, a.column),
                            EditPosition::new(b.line, b.column),
                        )
                    })
                    .collect();
                let cfg = services_dispatch.with(|s| s.user_settings.list_edit_config());
                let plan = cycle_typst_list(&src, &sels, &cfg);
                if !plan.edits.is_empty() {
                    apply_typst_edit_plan(plan, "Cycled Typst list type");
                }
            }
        }
        CommandId::TypstInsertPagebreak => {
            insert_snippet_at_caret("\n#pagebreak()\n".to_owned(), "Inserted #pagebreak()");
        }
        CommandId::TypstInsertMath => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let src = api.value();
                let sels: Vec<EditRange> = api
                    .selections()
                    .into_iter()
                    .map(|s| {
                        let (a, b) = if s.anchor <= s.head {
                            (s.anchor, s.head)
                        } else {
                            (s.head, s.anchor)
                        };
                        EditRange::new(
                            EditPosition::new(a.line, a.column),
                            EditPosition::new(b.line, b.column),
                        )
                    })
                    .collect();
                let plan = wrap_inline_math(&src, &sels);
                if !plan.edits.is_empty() || !plan.selections.is_empty() {
                    apply_typst_edit_plan(plan, "Inserted Typst inline math");
                }
            }
        }
        CommandId::TypstInsertMatrix => {
            matrix_modal.update(|m| m.open = !m.open);
        }
        CommandId::TypstToggleMathConceal => {
            let next = !math_conceal_enabled.get_untracked();
            math_conceal_enabled.set(next);
            save_typst_experience();
            toast_status.set(SharedString::from(if next {
                "Inline Typst Math Conceal: ON (Ctrl+Alt+S)"
            } else {
                "Inline Typst Math Conceal: OFF (Ctrl+Alt+S)"
            }));
        }
        CommandId::TypstPasteClipboardImage => {
            run_paste_clipboard_image();
        }
        CommandId::TypstPreviewFitWidth => {
            let (vw, _) = preview_viewport_size.get_untracked();
            let slide = typst_slide_mode.get_untracked();
            if let Some(pct) = typst_live.with_untracked(|st| {
                st.pages
                    .first()
                    .map(|p| compute_fit_width_zoom(p, vw, slide))
            }) {
                smooth_zoom.update(|z| z.set_preview_zoom_target(pct));
                pump_smooth_zoom();
                toast_status.set(SharedString::from(format!("Preview Fit Width ({pct:.0}%)")));
            }
        }
        CommandId::TypstPreviewFitPage => {
            let (vw, vh) = preview_viewport_size.get_untracked();
            let slide = typst_slide_mode.get_untracked();
            if let Some(pct) = typst_live.with_untracked(|st| {
                st.pages
                    .first()
                    .map(|p| compute_fit_page_zoom(p, vw, vh, slide))
            }) {
                smooth_zoom.update(|z| z.set_preview_zoom_target(pct));
                pump_smooth_zoom();
                toast_status.set(SharedString::from(format!("Preview Fit Page ({pct:.0}%)")));
            }
        }
        CommandId::TypstPreviewPopOut => {
            if !preview_area.with_untracked(|p| p.is_open()) {
                open_preview_for_active_tab();
            }
            let next = !preview_popout_open.get_untracked();
            preview_popout_open.set(next);
            toast_status.set(SharedString::from(if next {
                "Popped out Typst Preview window"
            } else {
                "Closed Pop-Out Typst Preview window"
            }));
        }
        CommandId::TypstPresentMode => {
            let already_open = presentation_state.with_untracked(|p| p.open);
            if already_open {
                presentation_state.update(PresentationState::stop);
                toast_status.set(SharedString::from("Exited Presentation Mode"));
            } else {
                if !preview_area.with_untracked(|p| p.is_open()) {
                    open_preview_for_active_tab();
                }
                let page_count = typst_live.with_untracked(|st| st.pages.len());
                let start_slide = preview_current_page.get_untracked();
                presentation_state.update(|p| p.start(start_slide, page_count));
                toast_status.set(SharedString::from("Presentation Mode active (Esc to exit)"));
            }
        }
        CommandId::TypstPreviewSearchToggle => {
            let will_open = !preview_search.with_untracked(|s| s.open);
            preview_search.update(|s| s.open = will_open);
            if will_open {
                request_text_layers_for_active_preview();
            }
        }
        CommandId::TypstPreviewModeCycle => {
            let mut next = PreviewLayoutSplit::Split;
            preview_layout_split.update(|m| {
                *m = m.next();
                next = *m;
            });
            toast_status.set(SharedString::from(format!(
                "Typst Layout: {}",
                next.label()
            )));
        }
        CommandId::TypstGoToDefinition => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let pos = api
                    .selections()
                    .last()
                    .map_or_else(EditorPosition::default, |s| s.head);
                run_go_to_definition_at(pos.line, pos.column);
            }
        }
        CommandId::TypstCodeActions => {
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let sel = api
                    .selections()
                    .last()
                    .copied()
                    .unwrap_or_else(|| EditorSelection::caret(EditorPosition::default()));
                let (s, e) = if sel.anchor <= sel.head {
                    (sel.anchor, sel.head)
                } else {
                    (sel.head, sel.anchor)
                };
                let (x, y) = api.caret_bounds().map_or((320.0, 160.0), |b| {
                    (b.page_bounds.origin.x.0, b.page_bounds.origin.y.0 + 22.0)
                });
                run_code_actions_at(EditorRange::new(s, e), x, y);
            }
        }
        CommandId::TypstRenameSymbol => {
            let pos = editor_ref
                .api::<EditorApi>()
                .and_then(|api| api.selections().last().map(|s| s.head))
                .unwrap_or_default();
            let src = buffer_text.get_untracked();
            let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
            let word = extract_word_around_byte(&src, byte_off);
            if word.is_empty() {
                toast_status.set(SharedString::from("Place cursor on a symbol to rename"));
            } else {
                rename_symbol_modal.set(RenameSymbolState {
                    open: true,
                    original_name: word.clone(),
                    new_name: word,
                    line: pos.line,
                    col: pos.column,
                });
            }
        }
        CommandId::TypstFindReferences => {
            let pos = editor_ref
                .api::<EditorApi>()
                .and_then(|api| api.selections().last().map(|s| s.head))
                .unwrap_or_default();
            let src = buffer_text.get_untracked();
            let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
            let sym_name = extract_word_around_byte(&src, byte_off);
            let lsp_opt = services_dispatch.with(|s| s.tinymist_lsp_handle());
            let active_title = wb.with_untracked(|w| {
                w.active_tab()
                    .map_or_else(|| "paper.typ".to_owned(), |t| t.title.clone())
            });
            spawn(async move {
                let items = blocking(move || {
                    let (lsp_ref, uri) = match lsp_opt.as_ref() {
                        Some((l, u)) => (Some(l), u.as_str()),
                        None => (None, "file:///paper.typ"),
                    };
                    let locs = ShellServices::query_lsp_references(
                        lsp_ref, uri, &src, pos.line, pos.column,
                    );
                    locs.into_iter()
                        .map(|loc| {
                            let filepath = parse_file_uri(&loc.uri);
                            let file_label = filepath
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .and_then(|n| n.to_str())
                                .map_or_else(|| active_title.clone(), str::to_owned);
                            let preview_line = if loc.uri == uri {
                                src.lines()
                                    .nth(loc.start_line as usize)
                                    .unwrap_or("")
                                    .trim()
                                    .to_owned()
                            } else if let Some(fp) = &filepath
                                && let Ok(raw) = std::fs::read_to_string(fp)
                            {
                                raw.lines()
                                    .nth(loc.start_line as usize)
                                    .unwrap_or("")
                                    .trim()
                                    .to_owned()
                            } else {
                                String::new()
                            };
                            ReferenceItem {
                                filepath,
                                file_label,
                                line: loc.start_line,
                                col: loc.start_col,
                                preview_line,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
                let count = items.len();
                references_popover.set(ReferencesPopoverState {
                    open: true,
                    symbol_name: if sym_name.is_empty() {
                        "symbol".to_owned()
                    } else {
                        sym_name
                    },
                    items,
                    selected_idx: 0,
                });
                toast_status.set(SharedString::from(format!("Found {count} reference(s)")));
            });
        }
        CommandId::TypstSignatureHelp => {
            let pos = editor_ref
                .api::<EditorApi>()
                .and_then(|api| api.selections().last().map(|s| s.head))
                .unwrap_or_default();
            refresh_signature_help_at(pos.line, pos.column, true);
        }
        CommandId::TypstPickColor => {
            let (pos, x, y) = editor_ref.api::<EditorApi>().map_or(
                (EditorPosition::default(), 280.0, 140.0),
                |api| {
                    let p = api
                        .selections()
                        .last()
                        .map_or_else(EditorPosition::default, |s| s.head);
                    let (cx, cy) = api.caret_bounds().map_or((280.0, 140.0), |b| {
                        (b.page_bounds.origin.x.0, b.page_bounds.origin.y.0 + 24.0)
                    });
                    (p, cx, cy)
                },
            );
            let src = buffer_text.get_untracked();
            let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
            if !open_color_picker_at_byte(byte_off, x, y) {
                toast_status.set(SharedString::from(
                    "Place cursor on or click a Typst rgb()/luma()/oklch() color literal",
                ));
            }
        }
        CommandId::TypstToggleHtmlPreview => {
            let next_html = !typst_live.with_untracked(|s| s.html_preview_mode);
            typst_live.update(|s| s.html_preview_mode = next_html);
            if let Some(tid) = preview_area
                .with_untracked(|p| p.active_source_id)
                .or_else(|| active_tab_id.get_untracked())
            {
                preview_area.update(|p| {
                    p.typst_states.entry(tid).or_default().html_preview_mode = next_html;
                });
                let src = buffer_text.get_untracked();
                start_typst_preview_for_tab(tid, src);
            }
            toast_status.set(SharedString::from(if next_html {
                "Typst Preview: Live HTML5 Mode"
            } else {
                "Typst Preview: Paged Vector Mode"
            }));
        }
        CommandId::TypstProfileDocument => {
            let src = buffer_text.get_untracked();
            toast_status.set(SharedString::from("Profiling Typst document..."));
            let svc = services_dispatch;
            spawn(async move {
                let res = svc.with_mut(|mut s| s.profile_typst_document(&src));
                match res {
                    Ok((path, summary)) => {
                        toast_status.set(SharedString::from(format!(
                            "Profile saved ({}) — {summary}",
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("profile.speedscope.json")
                        )));
                    }
                    Err(err) => {
                        toast_status.set(SharedString::from(format!("Profile failed: {err}")));
                    }
                }
            });
        }
        CommandId::TypstOpenExportModal => {
            export_modal.update(|m| m.open = !m.open);
        }
        CommandId::TypstAddReviewComment => {
            let file_key = active_file_key();
            let (sel_range, quote) = if let Some(api) = editor_ref.api::<EditorApi>() {
                let sel = api
                    .selections()
                    .last()
                    .copied()
                    .unwrap_or_else(|| EditorSelection::caret(EditorPosition::default()));
                let (s, e) = if sel.anchor <= sel.head {
                    (sel.anchor, sel.head)
                } else {
                    (sel.head, sel.anchor)
                };
                let q = api.selected_text();
                (EditorRange::new(s, e), q)
            } else {
                (
                    EditorRange::new(EditorPosition::default(), EditorPosition::default()),
                    String::new(),
                )
            };
            comment_composer.set(CommentComposerState {
                open: true,
                file_key,
                start_line: sel_range.start.line,
                start_col: sel_range.start.column,
                end_line: sel_range.end.line,
                end_col: sel_range.end.column,
                quote,
                reply_to_comment_id: None,
                author: "Author".to_owned(),
                body: String::new(),
            });
        }
        CommandId::TypstSaveSnapshot => {
            let file_key = active_file_key();
            let content = buffer_text.get_untracked();
            let count = active_snapshots.with_untracked(Vec::len) + 1;
            let label = format!("Snapshot #{count}");
            services_dispatch
                .with_mut(|mut s| s.record_document_snapshot(&file_key, &label, &content));
            refresh_review_and_snapshots();
            toast_status.set(SharedString::from(format!("Saved {label}")));
        }
        CommandId::ToggleSmoothScrolling => {
            let next = !smooth_scrolling.get_untracked();
            smooth_scrolling.set(next);
            save_typst_experience();
            toast_status.set(SharedString::from(if next {
                "Smooth Scrolling: ON"
            } else {
                "Smooth Scrolling: OFF"
            }));
        }
    };

    // Global VS Code + Tinymist default keyboard shortcuts (`KeyScope::App`, `When::Always`,
    // `OverFocused::Always`) plus reactive `Ctrl+K ...` chord engine.
    let cx_for_tab_idx = panel_cx;
    shortcuts::register_shell_shortcuts(
        shortcuts::ShortcutHandles {
            editor_ref,
            quick_open,
            go_to_line_open,
            context_menu,
            settings_open,
            summary_open,
            ws_popover_open,
            break_mode,
            typst_assist,
            chord_pending,
            toast_status,
        },
        dispatch,
        move |idx| {
            let target =
                wb.with_untracked(|w| w.workspace_tabs(w.active_workspace).get(idx).map(|t| t.id));
            if let Some(tid) = target {
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_idx, tid);
            }
        },
        move || {
            editor_completion_open.set(false);
            if presentation_state.with_untracked(|p| p.open) {
                presentation_state.update(PresentationState::stop);
                return true;
            }
            if code_actions_state.with_untracked(|c| c.open) {
                code_actions_state.update(|c| c.open = false);
                return true;
            }
            if export_modal.with_untracked(|m| m.open) {
                export_modal.update(|m| m.open = false);
                return true;
            }
            if matrix_modal.with_untracked(|m| m.open) {
                matrix_modal.update(|m| m.open = false);
                return true;
            }
            if comment_composer.with_untracked(|c| c.open) {
                comment_composer.update(|c| c.open = false);
                return true;
            }
            if rename_symbol_modal.with_untracked(|r| r.open) {
                rename_symbol_modal.update(|r| r.open = false);
                return true;
            }
            if references_popover.with_untracked(|r| r.open) {
                references_popover.update(|r| r.open = false);
                return true;
            }
            if color_picker_state.with_untracked(|c| c.open) {
                color_picker_state.update(|c| c.open = false);
                return true;
            }
            if signature_help_state.with_untracked(|s| s.open) {
                signature_help_state.update(|s| s.open = false);
                return true;
            }
            if hover_card.with_untracked(|h| h.open) {
                hover_card.update(|h| h.open = false);
                return true;
            }
            if snippet_session.with_untracked(Option::is_some) {
                snippet_session.set(None);
                return true;
            }
            false
        },
    );

    let copy_preview_selection = move || {
        let sel = preview_selection.with_untracked(|s| s.text.clone());
        if !sel.is_empty() {
            let chars = sel.chars().count();
            drop(set_clipboard(sel));
            toast_status.set(SharedString::from(format!(
                "Copied {chars} chars from Typst preview"
            )));
        }
    };

    let on_click_preview_sync = move |page_idx: usize, x_pt: f32, y_pt: f32| {
        let target_tab = preview_area
            .with_untracked(|p| p.active_source_id)
            .or_else(|| active_tab_id.get_untracked());
        let Some(tid) = target_tab else {
            return;
        };
        // Fast zero-subprocess in-process `typst-ide` click-to-source SyncTeX first!
        if let Some(session) = services.with(|s| s.get_in_process_typst_for_tab(tid.0))
            && let Some(jump) = session.ide_jump_from_click(page_idx, x_pt, y_pt)
        {
            match jump {
                InProcessJump::ExternalUrl(url) => {
                    on_open_external_url(url);
                }
                InProcessJump::InternalPage(target) => {
                    let y = typst_live.with_untracked(|st| {
                        compute_page_scroll_y_f32(
                            &st.pages,
                            target.page_index,
                            target.y_pt,
                            typst_zoom_f32.get_untracked(),
                            typst_slide_mode.get_untracked(),
                        )
                    });
                    let next_seq = preview_jump_seq.get_untracked().wrapping_add(1);
                    preview_jump_seq.set(next_seq);
                    preview_jump_flash.set(Some(PreviewJumpFlash {
                        page_index: target.page_index,
                        y_pt: target.y_pt,
                        seq: next_seq,
                    }));
                    preview_scroll_ref.scroll_to(nsh_core::geometry::point(px(0.0), px(y)), true);
                }
                InProcessJump::SourceLocation(target) => {
                    if active_tab_id.get_untracked() != Some(tid) {
                        wb.update(|w| {
                            w.activate_tab(tid);
                        });
                        active_tab_id.set(Some(tid));
                    }
                    suppress_editor_sync.set(true);
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        let pos =
                            EditorPosition::new(target.start_line as u32, target.start_col as u32);
                        api.set_selections(vec![EditorSelection::caret(pos)]);
                        api.reveal_position(pos, true);
                        api.focus();
                    }
                    toast_status.set(SharedString::from(format!(
                        "SyncTeX → L{}:{}",
                        target.start_line + 1,
                        target.start_col + 1
                    )));
                }
            }
            return;
        }
        if let Some(sync) = services.with(|s| s.tinymist_sync_for_tab(tid.0)) {
            sync.click_preview(page_idx, x_pt, y_pt);
        }
    };

    // Allow `Ctrl+C` to copy selected text from the Typst preview whenever preview text is selected.
    on_key_with(
        "mod+c",
        KeyOptions {
            scope: KeyScope::App,
            when: nsh_core::keymap::When::Always,
            repeat: false,
            pass_through: true,
            for_focus: false,
            over_focused: nsh_core::keymap::OverFocused::Always,
        },
        move |_| {
            let has_preview_sel = preview_selection.with_untracked(|s| !s.text.is_empty());
            if has_preview_sel {
                copy_preview_selection();
            }
        },
    );

    // Re-assert `Ctrl+J` (Toggle Bottom Panel) above `editor()`'s native `JoinLines` whenever
    // the editor gains focus so `Ctrl+J` works reliably everywhere just like VS Code.
    effect(move || {
        let _rev = editor_focus_rev.get();
        on_key_with(
            "mod+j",
            KeyOptions {
                scope: KeyScope::App,
                when: nsh_core::keymap::When::Always,
                repeat: false,
                pass_through: false,
                for_focus: false,
                over_focused: nsh_core::keymap::OverFocused::Always,
            },
            move |_| {
                chord_pending.set(false);
                dispatch(CommandId::ToggleTerminalDrawer);
            },
        );
    });

    // Reactive Typst smart-key scope: ONLY active while the code editor itself has keyboard focus,
    // no modal/popover/completion popup is open, and a `.typ` buffer is active (or a SnippetSession
    // is active). Because `on_key_with` bindings inside `effect(...)` auto-dispose on re-run, input
    // fields and non-Typst buffers keep 100% native `Enter`/`Tab`/`Backspace`/`Ctrl+V`, while Typst
    // buffers get zero double-newlines or trailing tabs!
    effect(move || {
        let _rev = editor_focus_rev.get();
        let has_snippet =
            snippet_session.with(|s| s.as_ref().is_some_and(SnippetSession::is_active));
        let is_typst_active = active_lang.get().as_str() == "typst";
        let modal_open = home_open.get()
            || hex_mode.get()
            || quick_open.get()
            || go_to_line_open.get()
            || settings_open.get()
            || break_mode.get()
            || editor_completion_open.get()
            || context_menu.with(|m| m.open)
            || typst_assist.with(|a| a.open)
            || export_modal.with(|m| m.open)
            || matrix_modal.with(|m| m.open)
            || code_actions_state.with(|c| c.open)
            || comment_composer.with(|c| c.open)
            || rename_symbol_modal.with(|r| r.open)
            || references_popover.with(|r| r.open)
            || color_picker_state.with(|c| c.open)
            || presentation_state.with(|p| p.open)
            || active_asset_preview.with(Option::is_some);
        if !editor_focused.get() || modal_open || (!is_typst_active && !has_snippet) {
            return;
        }

        let ed_key_opts = KeyOptions {
            scope: KeyScope::App,
            when: nsh_core::keymap::When::Always,
            repeat: false,
            pass_through: false,
            for_focus: false,
            over_focused: nsh_core::keymap::OverFocused::Always,
        };

        // Smart Typst `Tab`: 1) step active SnippetSession tabstops, 2) expand exact Typst snippet
        // trigger (`@a`, `FRAC`, `FIG`, etc. respecting math/markup scope), 3) smart list indent,
        // 4) fallback to native `EditorCommand::Indent`.
        on_key_with("tab", ed_key_opts, move |_| {
            let has_session = snippet_session
                .with_untracked(|s| s.as_ref().is_some_and(SnippetSession::is_active));
            if has_session {
                let mut next_range: Option<(usize, usize)> = None;
                let mut still_active = false;
                snippet_session.update(|opt| {
                    if let Some(sess) = opt.as_mut() {
                        next_range = sess.next_tabstop();
                        still_active = sess.is_active();
                    }
                    if !still_active {
                        *opt = None;
                    }
                });
                if let Some((s_byte, e_byte)) = next_range
                    && let Some(api) = editor_ref.api::<EditorApi>()
                {
                    let buf = api.value();
                    let p_s = byte_offset_to_utf16_pos(&buf, s_byte);
                    let p_e = byte_offset_to_utf16_pos(&buf, e_byte);
                    api.set_selections(vec![EditorSelection::new(p_s, p_e)]);
                }
                return;
            }
            if let Some(api) = editor_ref.api::<EditorApi>() {
                if active_lang.get_untracked().as_str() == "typst" {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        let cursor_byte = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
                        let ctx = detect_typst_context(&src, cursor_byte);
                        if let Some((start_byte, trigger)) =
                            extract_snippet_trigger_at_cursor(&src, cursor_byte, ctx)
                        {
                            let user_snips = services.with(|s| s.user_typst_snippets.clone());
                            if let Some(snip) = find_exact_typst_snippet(trigger, ctx, &user_snips)
                            {
                                let start_pos = byte_offset_to_utf16_pos(&src, start_byte);
                                expand_and_start_snippet(
                                    EditorRange::new(start_pos, pos),
                                    &snip.body,
                                    "Expanded Typst snippet",
                                );
                                return;
                            }
                        }
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        let caret_range =
                            EditRange::collapsed(EditPosition::new(pos.line, pos.column));
                        if let Some(plan) = handle_smart_tab(&src, &[caret_range], false, &cfg) {
                            apply_typst_edit_plan(plan, "Indented Typst list item");
                            return;
                        }
                    }
                }
                api.run(EditorCommand::Indent);
            }
        });

        // Smart Typst `Shift+Tab`: 1) step backward in active SnippetSession, 2) smart list outdent,
        // 3) fallback to native `EditorCommand::Outdent`.
        on_key_with("shift+tab", ed_key_opts, move |_| {
            let has_session = snippet_session
                .with_untracked(|s| s.as_ref().is_some_and(SnippetSession::is_active));
            if has_session {
                let mut prev_range: Option<(usize, usize)> = None;
                snippet_session.update(|opt| {
                    if let Some(sess) = opt.as_mut() {
                        prev_range = sess.prev_tabstop();
                    }
                });
                if let Some((s_byte, e_byte)) = prev_range
                    && let Some(api) = editor_ref.api::<EditorApi>()
                {
                    let buf = api.value();
                    let p_s = byte_offset_to_utf16_pos(&buf, s_byte);
                    let p_e = byte_offset_to_utf16_pos(&buf, e_byte);
                    api.set_selections(vec![EditorSelection::new(p_s, p_e)]);
                }
                return;
            }
            if let Some(api) = editor_ref.api::<EditorApi>() {
                if active_lang.get_untracked().as_str() == "typst" {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        let caret_range =
                            EditRange::collapsed(EditPosition::new(pos.line, pos.column));
                        if let Some(plan) = handle_smart_tab(&src, &[caret_range], true, &cfg) {
                            apply_typst_edit_plan(plan, "Outdented Typst list item");
                            return;
                        }
                    }
                }
                api.run(EditorCommand::Outdent);
            }
        });

        if is_typst_active {
            // Smart Typst `Ctrl+Enter`: continuation line aligned to list item text.
            on_key_with("ctrl+enter", ed_key_opts, move |_| {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        let plan = handle_smart_ctrl_enter(
                            &src,
                            EditPosition::new(pos.line, pos.column),
                            &cfg,
                        );
                        if !plan.edits.is_empty() {
                            apply_typst_edit_plan(plan, "Inserted Typst list continuation");
                            return;
                        }
                    }
                    api.run(EditorCommand::NewlineBelow);
                }
            });

            // Smart Typst `Enter`: list continuation/exit with native newline fallback.
            on_key_with("enter", ed_key_opts, move |_| {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        if let Some(plan) =
                            handle_smart_enter(&src, EditPosition::new(pos.line, pos.column), &cfg)
                        {
                            apply_typst_edit_plan(plan, "Continued Typst list");
                            return;
                        }
                    }
                    api.run(EditorCommand::Newline);
                }
            });

            // Smart Typst `Backspace`: smart list marker outdent with native backspace fallback.
            on_key_with(
                "backspace",
                KeyOptions {
                    repeat: true,
                    ..ed_key_opts
                },
                move |_| {
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        let sels = api.selections();
                        if sels.len() == 1 && sels[0].anchor == sels[0].head {
                            let pos = sels[0].head;
                            let src = api.value();
                            let cfg = services.with(|s| s.user_settings.list_edit_config());
                            if let Some(plan) = handle_smart_backspace(
                                &src,
                                EditPosition::new(pos.line, pos.column),
                                &cfg,
                            ) {
                                apply_typst_edit_plan(plan, "Smart outdented Typst list");
                                return;
                            }
                        }
                        api.run(EditorCommand::DeleteBackward);
                    }
                },
            );

            // Smart `Ctrl+V` in Typst: clipboard image -> `#image(...)`, URL over selection ->
            // `#link("url")[selection]`, otherwise native `EditorCommand::Paste`!
            on_key_with("mod+v", ed_key_opts, move |_| {
                let selected_now = editor_ref
                    .api::<EditorApi>()
                    .map(|api| api.selected_text())
                    .unwrap_or_default();
                spawn(async move {
                    if let Some(img) = nsh_core::prelude::clipboard_image().await
                        && decode_clipboard_image_data_uri(&img.url).is_some()
                    {
                        run_paste_clipboard_image();
                        return;
                    }
                    if !selected_now.is_empty() {
                        let clip_text = nsh_core::prelude::clipboard_string().await;
                        if !clip_text.is_empty()
                            && let Some(wrapped) =
                                format_url_paste_over_selection(&selected_now, &clip_text, false)
                        {
                            insert_snippet_at_caret(wrapped, "Wrapped selection in #link(...)");
                            return;
                        }
                    }
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.run(EditorCommand::Paste);
                    }
                });
            });

            // Instant Auto-Expand Math Snippets on Spacebar when `typst_auto_expand_math_snippets`
            // is enabled and caret is inside `$...$` math mode (without needing `Tab`).
            if auto_expand_math_snippets.get() {
                on_key_with("space", ed_key_opts, move |_| {
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        let sels = api.selections();
                        if sels.len() == 1 && sels[0].anchor == sels[0].head {
                            let pos = sels[0].head;
                            let src = api.value();
                            let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
                            let ctx = detect_typst_context(&src, byte_off);
                            if matches!(
                                ctx,
                                TypstCursorContext::MathInline | TypstCursorContext::MathDisplay
                            ) && let Some((start_byte, trigger)) =
                                extract_snippet_trigger_at_cursor(&src, byte_off, ctx)
                            {
                                let user_snips = services.with(|s| s.user_typst_snippets.clone());
                                if let Some(matched) =
                                    find_exact_typst_snippet(trigger, ctx, &user_snips)
                                {
                                    let start_pos = byte_offset_to_utf16_pos(&src, start_byte);
                                    expand_and_start_snippet(
                                        EditorRange::new(start_pos, pos),
                                        &matched.body,
                                        "Auto-expanded math snippet",
                                    );
                                    return;
                                }
                            }
                        }
                        api.insert(" ".to_owned());
                        let updated = api.value();
                        on_editor_text_changed(updated, "Edited");
                    }
                });
            }

            // Post-Move-Line Ordered List Renumbering (`Alt+Up` / `Alt+Down`).
            let move_line_and_renumber = move |cmd: EditorCommand| {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.run(cmd);
                    let updated = api.value();
                    let cur_line = api.selections().last().map_or(0, |s| s.head.line);
                    if auto_renumber_lists.get_untracked() {
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        let edits = renumber_ordered_lists(&updated, cur_line, &cfg);
                        if !edits.is_empty() {
                            let cur_sels: Vec<EditRange> = api
                                .selections()
                                .into_iter()
                                .map(|s| {
                                    EditRange::new(
                                        EditPosition::new(s.anchor.line, s.anchor.column),
                                        EditPosition::new(s.head.line, s.head.column),
                                    )
                                })
                                .collect();
                            apply_typst_edit_plan(
                                EditPlan {
                                    edits,
                                    selections: cur_sels,
                                },
                                "Moved line & renumbered ordered list",
                            );
                            return;
                        }
                    }
                    on_editor_text_changed(updated, "Moved line");
                }
            };
            on_key_with("alt+up", ed_key_opts, move |_| {
                move_line_and_renumber(EditorCommand::MoveLinesUp);
            });
            on_key_with("alt+down", ed_key_opts, move |_| {
                move_line_and_renumber(EditorCommand::MoveLinesDown);
            });
        }
    });

    let handle_studio_action = move |action: TypstStudioAction| match action {
        TypstStudioAction::OpenExportModal => dispatch(CommandId::TypstOpenExportModal),
        TypstStudioAction::ProfileDocument => dispatch(CommandId::TypstProfileDocument),
        TypstStudioAction::AddCommentOnSelection => dispatch(CommandId::TypstAddReviewComment),
        TypstStudioAction::ReplyToComment(id) => {
            comment_composer.set(CommentComposerState {
                open: true,
                file_key: active_file_key(),
                start_line: 0,
                start_col: 0,
                end_line: 0,
                end_col: 0,
                quote: String::new(),
                reply_to_comment_id: Some(id),
                author: "Author".to_owned(),
                body: String::new(),
            });
        }
        TypstStudioAction::ToggleResolveComment { id, resolved } => {
            services.with_mut(|mut s| {
                s.review_comments.set_resolved(&id, resolved);
                let _ = s.review_comments.save(&s.workspace_root);
            });
            refresh_review_and_snapshots();
            toast_status.set(SharedString::from(if resolved {
                "Resolved review comment"
            } else {
                "Reopened review comment"
            }));
        }
        TypstStudioAction::DeleteComment(id) => {
            services.with_mut(|mut s| {
                s.review_comments.delete_comment(&id);
                let _ = s.review_comments.save(&s.workspace_root);
            });
            refresh_review_and_snapshots();
            toast_status.set(SharedString::from("Deleted review comment"));
        }
        TypstStudioAction::SaveSnapshot => dispatch(CommandId::TypstSaveSnapshot),
        TypstStudioAction::RestoreSnapshot(snap_id) => {
            let restored = services.with(|s| {
                s.snapshot_history
                    .snapshot_by_id(snap_id)
                    .map(|sn| (sn.label.clone(), sn.content.clone()))
            });
            if let Some((label, content)) = restored {
                apply_buffer_edit(content, "Restored snapshot");
                toast_status.set(SharedString::from(format!("Restored {label}")));
            }
        }
    };

    let apply_lsp_code_action = move |action: LspCodeAction| {
        code_actions_state.update(|c| c.open = false);
        if !action.edits.is_empty()
            && let Some(api) = editor_ref.api::<EditorApi>()
        {
            let edits: Vec<EditorEdit> = action
                .edits
                .iter()
                .flat_map(|(_uri, file_edits)| file_edits.iter())
                .map(|e| {
                    EditorEdit::new(
                        EditorRange::new(
                            EditorPosition::new(e.start_line, e.start_col),
                            EditorPosition::new(e.end_line, e.end_col),
                        ),
                        e.new_text.clone(),
                    )
                })
                .collect();
            if !edits.is_empty() {
                api.edit(edits);
                let updated = api.value();
                on_editor_text_changed(updated, "Applied code action");
            }
            toast_status.set(SharedString::from(format!("Applied: {}", action.title)));
        } else {
            toast_status.set(SharedString::from(format!(
                "Code action selected: {}",
                action.title
            )));
        }
    };

    // If CLI startup opened a `.typ` or `.md` file directly, open its preview tab immediately.
    if !config.initial_files.is_empty() || config.start_in_note {
        let auto_preview = wb.with_untracked(|w| {
            w.active_tab().and_then(|t| {
                detect_preview_kind(
                    &t.language,
                    &t.title,
                    matches!(t.kind, TabKind::BufferNote { .. }),
                )
            })
        });
        if matches!(auto_preview, Some(PreviewKind::Typst))
            || (matches!(auto_preview, Some(PreviewKind::Markdown))
                && services.with(|s| s.user_settings.markdown_auto_preview))
        {
            open_preview_for_active_tab();
        }
    }

    // Live Windows / macOS taskbar notification badge (NSH 0.8.0+) showing active Typst error count.
    effect(move || {
        let count = if active_lang.get().as_str() == "typst" {
            typst_live.with(|st| {
                st.diagnostic_lines
                    .iter()
                    .filter(|l| !l.starts_with("[Warning]") && !l.starts_with("[Hint]"))
                    .count()
                    .min(99) as u32
            })
        } else {
            0
        };
        set_badge(count);
    });

    // Remember the last active sidebar panel so `Ctrl+B` / `F4` / `Ctrl+K B` restore it accurately.
    effect(move || {
        if let Some(panel) = active_panel.get() {
            last_active_panel.set(panel);
        }
    });

    // Track tab navigation history (`Alt+Left` / `Alt+Right`), lazily register Pygments lexers,
    // and auto-focus any matching preview tab in the right-side Tabbed Preview Area (0ms cached!).
    let prev_active_tab = signal(initial_active_id);
    effect(move || {
        let current_tab = active_tab_id.get();
        let prev = prev_active_tab.get_untracked();
        if current_tab != prev {
            if let Some(prev_id) = prev
                && nav_back.with_untracked(|v| v.last().copied() != Some(prev_id))
                && nav_forward.with_untracked(|v| v.last().copied() != Some(prev_id))
            {
                nav_back.update(|v| {
                    v.push(prev_id);
                    if v.len() > 64 {
                        v.remove(0);
                    }
                });
            }
            prev_active_tab.set(current_tab);
            selected_text_sig.set(String::new());
            context_menu.update(|m| m.open = false);
            snippet_session.set(None);
            hover_card.update(|h| h.open = false);
            code_actions_state.update(|c| c.open = false);
            active_asset_preview.set(None);
            refresh_review_and_snapshots();
            if let Some(tid) = current_tab
                && preview_area.with_untracked(|p| p.has_tab(tid))
            {
                select_preview_tab(tid);
            }
        }
        let lang = active_lang.get();
        ensure_pygments_highlighter(lang.as_str());
    });

    let handle_context_menu_action = move |action: ContextMenuAction| {
        context_menu.update(|m| m.open = false);
        match action {
            ContextMenuAction::ReplaceWord { span, replacement } => {
                replace_word_span(span, replacement);
            }
            ContextMenuAction::AddToDictionary(word) => add_word_to_dict(word),
            ContextMenuAction::IgnoreWord(word) => ignore_word_session(word),
            ContextMenuAction::EditorCmd(ed_cmd) => {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.focus();
                    api.run(ed_cmd);
                    let updated = api.value();
                    if updated != buffer_text.get_untracked() {
                        on_editor_text_changed(updated, "Edited");
                    }
                }
            }
            ContextMenuAction::ShellCmd(cmd) => dispatch(cmd),
        }
    };

    let services_for_term = services;
    let services_for_whichkey = services;
    let cx_for_tabs = panel_cx;
    let cx_for_subrow = panel_cx;
    let cx_for_ws_pop = panel_cx;

    view()
        .test_id("ecclesia-workbench")
        .flex_1()
        .flex_col()
        .relative()
        .bg(move || theme().background)
        .on_file_drag_enter(move |_e: &FileDragEvent| {
            file_drag_active.set(true);
        })
        .on_file_drag_leave(move || {
            file_drag_active.set(false);
        })
        .on_file_drop(move |e: &FileDropEvent| {
            file_drag_active.set(false);
            let mut opened_files = 0_usize;
            let mut opened_folder: Option<String> = None;
            let mut last_single_status = false;
            for uri in &e.uris {
                if let Some(path) = parse_file_uri(uri) {
                    if path.is_dir() {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map_or_else(|| path.display().to_string(), ToOwned::to_owned);
                        open_folder_in_sidebar(path);
                        opened_folder = Some(name);
                    } else if open_local_path(path) {
                        opened_files += 1;
                        last_single_status = true;
                    }
                }
            }
            if opened_files > 1 {
                if let Some(folder) = opened_folder {
                    toast_status.set(SharedString::from(format!(
                        "Opened folder {folder} + {opened_files} file(s)"
                    )));
                } else {
                    toast_status.set(SharedString::from(format!(
                        "Opened {opened_files} dropped file(s)"
                    )));
                }
            } else if opened_files == 1 && !last_single_status {
                toast_status.set(SharedString::from("Opened dropped file"));
            }
        })
        .on_wheel(move |e: &WheelEvent| {
            if e.modifiers.ctrl || e.modifiers.cmd {
                let (_, dy) = e.delta.xy();
                if dy < 0.0 {
                    dispatch(CommandId::TypstPreviewZoomIn);
                } else if dy > 0.0 {
                    dispatch(CommandId::TypstPreviewZoomOut);
                }
            }
        })
        .text_color(move || theme().foreground)
        // 1. Custom Frameless Vivaldi Title & O(1) Tab Bar
        // NOTE: Do NOT call `.pl()` / `.pr()` directly on `title_bar()` because `nsh_base::title_bar`
        // reserves native macOS traffic-light and Windows caption insets via its own horizontal padding.
        .child(
            title_bar()
                .h(px(metrics.title_bar_height))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .px(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        // Home / Start Page button
                        .child(
                            view().window_drag(false).child(
                                button()
                                    .accessibility_label("Start Page")
                                    .on_press(move || dispatch(CommandId::ToggleStartPage))
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .bg(move || {
                                        if home_open.get() {
                                            theme().background
                                        } else {
                                            theme().sidebar
                                        }
                                    })
                                    .hover(|s| s.bg(move || theme().accent))
                                    .child(icon_view(Icon::Home, 15.0)),
                            ),
                        )
                        // Workspace Switcher Pill (NSH 0.8.0 accessible popup semantics)
                        .child(
                            view().window_drag(false).child(
                                button()
                                    .accessibility_label("Switch Workspace")
                                    .has_popup(true)
                                    .expanded(move || Some(ws_popover_open.get()))
                                    .on_press(move || ws_popover_open.update(|o| *o = !*o))
                                    .h(px(28.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .hover(|s| s.bg(move || theme().accent))
                                    .child(
                                        text(move || {
                                            wb.with(|w| {
                                                w.current_workspace().map_or_else(
                                                    || "Default Workspace".to_owned(),
                                                    |ws| ws.name.clone(),
                                                )
                                            })
                                        })
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().secondary_foreground),
                                    )
                                    .child(
                                        text(move || {
                                            wb.with(|w| {
                                                format!(
                                                    "({})",
                                                    w.workspace_tab_count(w.active_workspace)
                                                )
                                            })
                                        })
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    )
                                    .child(icon_view(Icon::ChevronDown, 12.0)),
                            ),
                        )
                        // O(1) Bounded Colored Tab Strip (windowed around active tab, with per-tab close).
                        // Empty space to the right of open tabs remains draggable to move the window!
                        .child(
                            view()
                                .test_id("titlebar-tab-strip")
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(each(
                                    move || {
                                        wb.with(|w| {
                                            const MAX_VISIBLE: usize = 12;
                                            let all = w.workspace_tabs(w.active_workspace);
                                            if all.len() <= MAX_VISIBLE {
                                                return all.into_iter().cloned().collect::<Vec<_>>();
                                            }
                                            let active_idx = w
                                                .active_tab()
                                                .and_then(|at| {
                                                    all.iter().position(|t| t.id == at.id)
                                                })
                                                .unwrap_or(0);
                                            let half = MAX_VISIBLE / 2;
                                            let start = active_idx
                                                .saturating_sub(half)
                                                .min(all.len().saturating_sub(MAX_VISIBLE));
                                            all[start..start + MAX_VISIBLE]
                                                .iter()
                                                .copied()
                                                .cloned()
                                                .collect::<Vec<_>>()
                                        })
                                    },
                                    |t| t.id,
                                    move |tab_sig, _idx| {
                                        let tab_id = tab_sig.get_untracked().id;
                                        let cx_click = cx_for_tabs;
                                        let cx_close = cx_for_tabs;
                                        let is_active = move || {
                                            !home_open.get()
                                                && wb.with(|w| {
                                                    w.active_tab().map(|t| t.id) == Some(tab_id)
                                                })
                                        };
                                        view()
                                            .window_drag(false)
                                            .h(px(metrics.tab_height))
                                            .flex_row()
                                            .items_center()
                                            .rounded(move || {
                                                if wb.with(|w| {
                                                    w.tab_style == TabVisualStyle::Vivaldi
                                                }) {
                                                    theme().radius * 0.85
                                                } else {
                                                    px(4.0)
                                                }
                                            })
                                            .bg(move || {
                                                if is_active() {
                                                    theme().background
                                                } else {
                                                    theme().sidebar
                                                }
                                            })
                                            .border_1()
                                            .border_color(move || {
                                                if is_active() {
                                                    theme().border
                                                } else {
                                                    theme().sidebar
                                                }
                                            })
                                            .child(
                                                button()
                                                    .on_press(move || {
                                                        home_open.set(false);
                                                        hex_mode.set(false);
                                                        activate_tab_in_context(&cx_click, tab_id);
                                                    })
                                                    .h(px(metrics.tab_height))
                                                    .pl(px(10.0))
                                                    .pr(px(6.0))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .child(when(
                                                        move || tab_sig.get().pinned,
                                                        move || icon_view(Icon::Pin, 11.0),
                                                    ))
                                                    .child(
                                                        text(move || {
                                                            let t = tab_sig.get();
                                                            if t.dirty {
                                                                format!("● {}", t.title)
                                                            } else {
                                                                t.title
                                                            }
                                                        })
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || theme().foreground),
                                                    ),
                                            )
                                            .child(when(
                                                move || !tab_sig.get().pinned,
                                                move || {
                                                    button()
                                                        .accessibility_label(format!(
                                                            "Close {}",
                                                            tab_sig.get_untracked().title
                                                        ))
                                                        .on_press(move || {
                                                            close_preview_tab(tab_id);
                                                            cx_close.wb.update(|w| {
                                                                w.close_tab(tab_id);
                                                            });
                                                            sync_active_tab_into_signals(&cx_close);
                                                        })
                                                        .w(px(18.0))
                                                        .h(px(18.0))
                                                        .mr(px(4.0))
                                                        .rounded(px(4.0))
                                                        .items_center()
                                                        .justify_center()
                                                        .hover(|s| s.bg(move || theme().accent))
                                                        .child(icon_view(Icon::Close, 10.0))
                                                },
                                            ))
                                    },
                                )),
                        )
                        // `+` Quick New Buffer Note button
                        .child(
                            view().window_drag(false).flex_shrink(0.0).child(
                                button()
                                    .accessibility_label("New Buffer Note")
                                    .on_press(move || dispatch(CommandId::NewBufferNote))
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .child(icon_view(Icon::Plus, 14.0)),
                            ),
                        )
                        // Trash Restore pill (when items exist in Trash)
                        .child(when(
                            move || wb.with(|w| !w.closed_trash.is_empty()),
                            move || {
                                view().window_drag(false).flex_shrink(0.0).child(action_button(
                                    move || format!("Trash ({})", wb.with(|w| w.closed_trash.len())),
                                    ButtonVariant::Ghost,
                                    move || dispatch(CommandId::RestoreLastClosed),
                                ))
                            },
                        ))
                        // Tile Layout toggle
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button(
                                move || {
                                    wb.with(|w| {
                                        w.current_workspace()
                                            .map_or("Single", |ws| ws.tile_layout.label())
                                    })
                                },
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::CycleTileLayout),
                            ),
                        ))
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button(
                                "Quick Commands (F2)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::ToggleQuickCommands),
                            ),
                        ))
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button(
                                move || if dark_mode.get() { "Light" } else { "Dark" },
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::ToggleAppearance),
                            ),
                        ))
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button(
                                "Theme",
                                ButtonVariant::Secondary,
                                move || dispatch(CommandId::CycleThemeFamily),
                            ),
                        ))
                        // Clear >=2 cm (~80 logical px) draggable buffer before window minimize/maximize/close (1)
                        .child(
                            view()
                                .test_id("titlebar-caption-spacer")
                                .w(px(80.0))
                                .h_full()
                                .flex_shrink(0.0),
                        ),
                ),
        )
        // 1b. Two-Level Colored Tab Stack Secondary Sub-Row (Vivaldi signature feature!)
        .child(when(
            move || {
                wb.with(|w| {
                    w.stack_display_mode == StackDisplayMode::TwoLevel
                        && w.active_tab().and_then(|t| t.stack_id).is_some()
                })
            },
            move || {
                let cx_sub = cx_for_subrow;
                view()
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(move || theme().background)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(pill_badge(move || {
                        wb.with(|w| {
                            let sid = w.active_tab().and_then(|t| t.stack_id);
                            sid.and_then(|id| w.stacks.iter().find(|s| s.id == id))
                                .map_or_else(|| "Stack".to_owned(), |s| format!("Stack: {}", s.name))
                        })
                    }))
                    .child(each(
                        move || {
                            wb.with(|w| {
                                let Some(sid) = w.active_tab().and_then(|t| t.stack_id) else {
                                    return Vec::new();
                                };
                                w.tabs
                                    .iter()
                                    .filter(|t| t.stack_id == Some(sid))
                                    .cloned()
                                    .collect::<Vec<_>>()
                            })
                        },
                        |t| t.id,
                        move |sub_sig, _idx| {
                            let tid = sub_sig.get_untracked().id;
                            let cx_c = cx_sub;
                            button()
                                .on_press(move || {
                                    home_open.set(false);
                                    activate_tab_in_context(&cx_c, tid);
                                })
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .bg(move || {
                                    if wb.with(|w| w.active_tab().map(|t| t.id) == Some(tid)) {
                                        theme().accent
                                    } else {
                                        theme().sidebar
                                    }
                                })
                                .child(
                                    text(move || sub_sig.get().title)
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                )
                        },
                    ))
                    .child(view().flex_1())
                    .child(
                        text("Two-Level Stack")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        // 2. Main Workbench Row: Thin 38px 10-Icon Rail + Collapsible Drawer + Editor / Start Page
        .child(
            view()
                .flex_1()
                .flex_row()
                // Left 38px Vivaldi Icon Rail (all 10 panels)
                .child(
                    view()
                        .w(px(metrics.rail_width))
                        .py(px(6.0))
                        .gap_1()
                        .items_center()
                        .bg(move || theme().sidebar)
                        .border_r_1()
                        .border_color(move || theme().border)
                        .child(rail_button(active_panel, SidePanel::Explorer, Icon::Folder))
                        .child(rail_button(active_panel, SidePanel::Workspaces, Icon::Layers))
                        .child(rail_button(active_panel, SidePanel::BufferNotes, Icon::FileText))
                        .child(rail_button(active_panel, SidePanel::Search, Icon::Search))
                        .child(rail_button(active_panel, SidePanel::SourceControl, Icon::GitBranch))
                        .child(rail_button(active_panel, SidePanel::TypstStudio, Icon::BookOpen))
                        .child(rail_button(active_panel, SidePanel::Outline, Icon::Bookmark))
                        .child(rail_button(active_panel, SidePanel::Diagnostics, Icon::AlertTriangle))
                        .child(rail_button(active_panel, SidePanel::Sessions, Icon::Archive))
                        .child(rail_button(active_panel, SidePanel::Terminal, Icon::Terminal))
                        .child(view().flex_1())
                        .child(rail_icon_button(
                            Icon::Settings,
                            "Settings (Typst & Tinymist Paths)",
                            move || settings_open.get(),
                            move || dispatch(CommandId::ToggleSettingsModal),
                        )),
                )
                // Active Side Panel Drawer
                .child(when(
                    move || active_panel.get().is_some(),
                    {
                        let cx_drawer = panel_cx;
                        move || {
                            side_panel_drawer(
                                cx_drawer,
                                metrics.drawer_default_width,
                                dispatch,
                                apply_buffer_edit,
                                insert_snippet_at_caret,
                                replace_spell_issue,
                                add_word_to_dict,
                                handle_typst_export,
                                refresh_typst_fonts,
                                open_note_item,
                                move |line_1, col_1| {
                                    jump_to_line_col(
                                        line_1.saturating_sub(1),
                                        col_1.saturating_sub(1),
                                    );
                                },
                                handle_studio_action,
                            )
                        }
                    },
                ))
                // Right Main Column: Start Page OR (Breadcrumbs + Tiled Canvas + Terminal Drawer)
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .bg(move || theme().background)
                        .child(when(
                            move || home_open.get(),
                            {
                                let cx_home = panel_cx;
                                move || {
                                    start_page_view(
                                        wb,
                                        move |ws_id: WorkspaceId| {
                                            cx_home.wb.update(|w| w.switch_workspace(ws_id));
                                            sync_active_tab_into_signals(&cx_home);
                                        },
                                        dispatch,
                                        move || home_open.set(false),
                                    )
                                }
                            },
                        ))
                        .child(when(
                            move || !home_open.get(),
                            move || {
                                let svc_term = services_for_term;
                                let svc_wk = services_for_whichkey;
                                view()
                                    .flex_1()
                                    .flex_col()
                                    // Unified Row (3): Breadcrumbs + Preview Tabs (2) + Far-Right Preview Controls (8) & (9)
                                    .child(
                                        view()
                                            .test_id("unified-breadcrumbs-row")
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .bg(move || theme().background)
                                            .border_b_1()
                                            .border_color(move || theme().border)
                                            .child(
                                                text(move || {
                                                    let ws = wb.with(|w| {
                                                        w.current_workspace()
                                                            .map_or_else(|| "Workspace".to_owned(), |x| x.name.clone())
                                                    });
                                                    let title = wb.with(|w| {
                                                        w.active_tab()
                                                            .map_or_else(|| "Untitled".to_owned(), |t| t.title.clone())
                                                    });
                                                    let outline = extract_outline(
                                                        &buffer_text.get(),
                                                        active_lang.get().as_str(),
                                                    );
                                                    let crumbs = compute_breadcrumbs(&outline, 0);
                                                    if let Some(first) = crumbs.first() {
                                                        format!("{ws}  ›  {title}  ›  {}", first.label)
                                                    } else {
                                                        format!("{ws}  ›  {title}")
                                                    }
                                                })
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                            )
                                            .child(when(
                                                move || hex_mode.get(),
                                                move || pill_badge("HEX INSPECTOR"),
                                            ))
                                            .child(when(
                                                move || {
                                                    input_profile.get() != InputProfile::StandardVsCode
                                                },
                                                move || {
                                                    let leader_count = svc_wk.with(|s| {
                                                        s.which_key
                                                            .lookup(&[])
                                                            .map_or(0, |v| v.len())
                                                    });
                                                    pill_badge(format!(
                                                        "LazyVim · <Space> ({leader_count} groups)"
                                                    ))
                                                },
                                            ))
                                            .child(view().flex_1().min_w(px(8.0)))
                                            // Preview Tabs (2) placed inside the right half of Row (3)
                                            .child(when(
                                                move || !hex_mode.get() && preview_area.with(PreviewAreaState::is_open),
                                                move || {
                                                    preview_tab_bar_view(
                                                        preview_area,
                                                        select_preview_tab,
                                                        close_preview_tab,
                                                    )
                                                },
                                            ))
                                            // Typst Preview Toolbar Groups (8) [from (6)] & (9) [from (7)] at far right of Row (3)
                                            .child(when(
                                                move || {
                                                    !hex_mode.get()
                                                        && preview_area.with(|p| {
                                                            p.active_tab().is_some_and(|t| {
                                                                t.kind == PreviewKind::Typst
                                                            })
                                                        })
                                                },
                                                move || {
                                                    let toolbar_sigs = make_preview_signals();
                                                    typst_top_toolbar_controls(
                                                        toolbar_sigs,
                                                        move || {
                                                            dispatch(
                                                                CommandId::ToggleTypstPreviewDarkMode,
                                                            )
                                                        },
                                                        move || {
                                                            dispatch(CommandId::TypstPreviewFitWidth)
                                                        },
                                                        move || {
                                                            dispatch(CommandId::TypstPreviewFitPage)
                                                        },
                                                        move || {
                                                            dispatch(CommandId::TypstPreviewPopOut)
                                                        },
                                                        move || {
                                                            dispatch(CommandId::TypstPresentMode)
                                                        },
                                                        move || {
                                                            dispatch(
                                                                CommandId::TypstPreviewModeCycle,
                                                            )
                                                        },
                                                        move || {
                                                            dispatch(
                                                                CommandId::TypstToggleHtmlPreview,
                                                            )
                                                        },
                                                        move || {
                                                            dispatch(CommandId::ToggleTypstPinMain)
                                                        },
                                                        move || {
                                                            dispatch(CommandId::ToggleTypstAssist)
                                                        },
                                                        move || {
                                                            dispatch(CommandId::FormatTypstDocument)
                                                        },
                                                        move || {
                                                            dispatch(CommandId::TypstOpenExportModal)
                                                        },
                                                        trigger_typst_compile,
                                                    )
                                                },
                                            )),
                                    )
                                    // Tiled Editor + Native NSH Markdown Preview + System Typst Live Preview
                                    .child(
                                        view()
                                            .flex_1()
                                            .flex_row()
                                            // Primary Buffer Editor (hidden when active preview is PreviewOnly)
                                            .child(when(
                                                move || {
                                                    let md_preview_only = preview_area.with(|p| {
                                                        p.active_tab().is_some_and(|t| {
                                                            t.kind == PreviewKind::Markdown
                                                        })
                                                    }) && md_mode.get()
                                                        == MarkdownViewMode::PreviewOnly
                                                        && !hex_mode.get();
                                                    let typst_preview_only = preview_area.with(|p| {
                                                        p.active_tab().is_some_and(|t| {
                                                            t.kind == PreviewKind::Typst
                                                        })
                                                    }) && preview_layout_split.get()
                                                        == PreviewLayoutSplit::PreviewOnly
                                                        && !hex_mode.get();
                                                    !md_preview_only && !typst_preview_only
                                                },
                                                move || {
                                                    view()
                                                        .flex_1()
                                                        .flex_col()
                                                        .on_wheel(move |e: &WheelEvent| {
                                                            if !(e.modifiers.ctrl || e.modifiers.cmd)
                                                                && !e.modifiers.alt
                                                                && smooth_scrolling.get_untracked()
                                                            {
                                                                let (_, dy) = e.delta.xy();
                                                                smooth_scroll.update(|st| {
                                                                    st.on_wheel_impulse(dy);
                                                                });
                                                            }
                                                        })
                                                        .child(when(
                                                            move || {
                                                                !hex_mode.get()
                                                                    && active_asset_preview
                                                                        .with(Option::is_some)
                                                            },
                                                            move || {
                                                                let asset_sig = signal(
                                                                    active_asset_preview
                                                                        .get_untracked()
                                                                        .unwrap_or_else(|| {
                                                                            AssetPreviewInfo {
                                                                                kind: typst_modals::AssetPreviewKind::Image,
                                                                                path: PathBuf::new(),
                                                                                file_name: String::new(),
                                                                                extension: String::new(),
                                                                                source_uri: String::new(),
                                                                                file_size_bytes: 0,
                                                                                dimensions_label: None,
                                                                                font_family: String::new(),
                                                                                relative_path: String::new(),
                                                                            }
                                                                        }),
                                                                );
                                                                effect(move || {
                                                                    if let Some(info) =
                                                                        active_asset_preview.get()
                                                                    {
                                                                        asset_sig.set(info);
                                                                    }
                                                                });
                                                                asset_preview_pane(
                                                                    asset_sig,
                                                                    move |snip, status| {
                                                                        active_asset_preview
                                                                            .set(None);
                                                                        insert_snippet_at_caret(
                                                                            snip, status,
                                                                        );
                                                                    },
                                                                    move || {
                                                                        active_asset_preview
                                                                            .set(None);
                                                                    },
                                                                )
                                                            },
                                                        ))
                                                        .child(when(
                                                            move || {
                                                                !hex_mode.get()
                                                                    && active_asset_preview
                                                                        .with(Option::is_none)
                                                            },
                                                            move || {
                                                                view()
                                                                    .flex_1()
                                                                    .flex_col()
                                                                    // Key `editor()` strictly by `active_tab_id` so keystrokes
                                                                    // never re-evaluate `each` and tab switches never leak undo.
                                                                    .child(each(
                                                                        move || {
                                                                            active_tab_id
                                                                                .get()
                                                                                .into_iter()
                                                                                .collect::<Vec<_>>()
                                                                        },
                                                                        |id| *id,
                                                                        move |tid_sig, _idx| {
                                                                            let initial_text =
                                                                                buffer_text
                                                                                    .get_untracked();
                                                                            let svc_comp = services;
                                                                            let svc_hover = services;
                                                                            let svc_def = services;
                                                                            let ed_for_comp =
                                                                                editor_ref;
                                                                            let ed_for_sync =
                                                                                editor_ref;
                                                                            let ed_for_sel =
                                                                                editor_ref;
                                                                            let ed_for_scroll =
                                                                                editor_ref;
                                                                            let ed_for_def =
                                                                                editor_ref;
                                                                            effect(move || {
                                                                                let _tid =
                                                                                    tid_sig.get();
                                                                                let expected =
                                                                                    buffer_text
                                                                                        .get_untracked();
                                                                                if let Some(api) =
                                                                                    ed_for_sync
                                                                                        .api::<EditorApi>()
                                                                                    && api.value()
                                                                                        != expected
                                                                                {
                                                                                    api.set_value(
                                                                                        expected,
                                                                                    );
                                                                                }
                                                                            });
                                                                            editor()
                                                                                .flex_1()
                                                                                .auto_focus(true)
                                                                                .font_size(move || {
                                                                                    px(editor_font_size
                                                                                        .get())
                                                                                })
                                                                                .line_height(
                                                                                    move || {
                                                                                        px(editor_font_size
                                                                                            .get()
                                                                                            * 1.54)
                                                                                    },
                                                                                )
                                                                                .component_ref(
                                                                                    &editor_ref,
                                                                                )
                                                                                .default_value(
                                                                                    initial_text,
                                                                                )
                                                                                .language(
                                                                                    move || {
                                                                                        Some(
                                                                                            active_lang
                                                                                                .get(),
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .line_numbers(move || {
                                                                                    show_line_numbers
                                                                                        .get()
                                                                                })
                                                                                .soft_wrap(move || {
                                                                                    word_wrap.get()
                                                                                })
                                                                                .show_whitespaces(
                                                                                    move || {
                                                                                        show_whitespaces
                                                                                            .get()
                                                                                    },
                                                                                )
                                                                                .folding(true)
                                                                                .fold_ranges(move || {
                                                                                    if active_lang.get().as_str() != "typst" {
                                                                                        return None;
                                                                                    }
                                                                                    let ranges = lsp_folding_ranges.get();
                                                                                    if ranges.is_empty() {
                                                                                        None
                                                                                    } else {
                                                                                        Some(
                                                                                            ranges
                                                                                                .into_iter()
                                                                                                .filter(|r| r.end_line > r.start_line)
                                                                                                .map(|r| EditorFoldRange::new(r.start_line, r.end_line))
                                                                                                .collect(),
                                                                                        )
                                                                                    }
                                                                                })
                                                                                .indent_guides(true)
                                                                                .active_line(true)
                                                                                .completion(move || {
                                                                                    active_lang
                                                                                        .get()
                                                                                        .as_str()
                                                                                        == "typst"
                                                                                })
                                                                                .completion_trigger_characters(
                                                                                    vec![
                                                                                        SharedString::from("#"),
                                                                                        SharedString::from("."),
                                                                                        SharedString::from("@"),
                                                                                        SharedString::from("<"),
                                                                                    ],
                                                                                )
                                                                                .decorations(move || {
                                                                                    let lang = active_lang.get();
                                                                                    let conceal_on = math_conceal_enabled.get();
                                                                                    let mode_str = math_conceal_mode.get();
                                                                                    let caret_lines = active_caret_lines.get();
                                                                                    let comments = active_review_comments.get();
                                                                                    let hints = lsp_inlay_hints.get();
                                                                                    let sem_tokens = lsp_semantic_tokens.get();
                                                                                    buffer_text.with(|src| {
                                                                                        build_typst_editor_decorations(
                                                                                            src,
                                                                                            lang.as_str(),
                                                                                            conceal_on,
                                                                                            &mode_str,
                                                                                            &caret_lines,
                                                                                            &comments,
                                                                                            &hints,
                                                                                            &sem_tokens,
                                                                                        )
                                                                                    })
                                                                                })
                                                                                .on_text_press(move |ev: &EditorTextPressEvent| {
                                                                                    if active_lang.get_untracked().as_str() != "typst"
                                                                                        || ev.modifiers.ctrl
                                                                                        || ev.modifiers.cmd
                                                                                    {
                                                                                        return;
                                                                                    }
                                                                                    let src = buffer_text.get_untracked();
                                                                                    let byte_off = utf16_pos_to_byte_offset(
                                                                                        &src,
                                                                                        ev.position.line,
                                                                                        ev.position.column,
                                                                                    );
                                                                                    let _ = open_color_picker_at_byte(
                                                                                        byte_off,
                                                                                        ev.page_position.x.0,
                                                                                        ev.page_position.y.0 + 18.0,
                                                                                    );
                                                                                })
                                                                                .blocks(move || {
                                                                                    let lang = active_lang.get();
                                                                                    let comments = active_review_comments.get();
                                                                                    typst_live.with(|live| {
                                                                                        build_typst_editor_blocks(
                                                                                            live,
                                                                                            lang.as_str(),
                                                                                            &comments,
                                                                                        )
                                                                                    })
                                                                                })
                                                                                .render_block(move |block: &EditorBlock| {
                                                                                    render_editor_inline_block(
                                                                                        block,
                                                                                        typst_live,
                                                                                        active_review_comments,
                                                                                        handle_studio_action,
                                                                                    )
                                                                                })
                                                                                .on_scroll(
                                                                                    move |ev: &EditorEvent| {
                                                                                        let EditorEvent::Scroll(offset, content_size, size) = *ev else {
                                                                                            return;
                                                                                        };
                                                                                        let max_y = (content_size.height.0 - size.height.0).max(0.0);
                                                                                        editor_scroll_x.set(offset.x.0);
                                                                                        editor_scroll_max_y.set(max_y);
                                                                                        editor_viewport_h.set(size.height.0.max(120.0));
                                                                                        if smooth_scrolling.get_untracked() {
                                                                                            let prev_y = smooth_scroll.with_untracked(|s| s.visual_y);
                                                                                            let mut rewind = None;
                                                                                            smooth_scroll.update(|st| {
                                                                                                rewind = st.absorb_platform_step(prev_y, offset.y.0, max_y);
                                                                                            });
                                                                                            if let Some(hold_y) = rewind {
                                                                                                if let Some(api) = ed_for_scroll.api::<EditorApi>() {
                                                                                                    api.set_scroll_offset(nsh_core::geometry::point(offset.x, px(hold_y)));
                                                                                                }
                                                                                                pump_smooth_scroll();
                                                                                            }
                                                                                        } else {
                                                                                            smooth_scroll.update(|st| {
                                                                                                st.cancel_on_external_scroll(offset.y.0, max_y);
                                                                                            });
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_hover(move |ev: &EditorHoverEvent| {
                                                                                    if active_lang.get_untracked().as_str() != "typst"
                                                                                        || !hover_periscope.get_untracked()
                                                                                    {
                                                                                        return;
                                                                                    }
                                                                                    let pos = ev.position;
                                                                                    let x = ev.page_bounds.origin.x.0;
                                                                                    let y = ev.page_bounds.origin.y.0 + ev.page_bounds.size.height.0 + 4.0;
                                                                                    let src = buffer_text.get_untracked();
                                                                                    let lsp_opt = svc_hover.with(|s| s.tinymist_lsp_handle());
                                                                                    let inproc_opt = active_tab_id
                                                                                        .get_untracked()
                                                                                        .and_then(|tid| svc_hover.with(|s| s.get_in_process_typst_for_tab(tid.0)));
                                                                                    spawn(async move {
                                                                                        let info = blocking(move || {
                                                                                            if let Some((lsp, uri)) = lsp_opt
                                                                                                && let Some(lsp_info) = ShellServices::query_lsp_hover_rich(
                                                                                                    &lsp, &uri, &src, pos.line, pos.column,
                                                                                                )
                                                                                            {
                                                                                                return Some(lsp_info);
                                                                                            }
                                                                                            if let Some(sess) = inproc_opt
                                                                                                && let Some(ide_tip) = sess.ide_hover_tooltip(pos.line, pos.column)
                                                                                            {
                                                                                                return Some(ide_tip);
                                                                                            }
                                                                                            let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
                                                                                            let word = extract_word_around_byte(&src, byte_off);
                                                                                            lookup_typst_doc(&word).map(|doc| {
                                                                                                let body = format!(
                                                                                                    "`{}`\n\n{}\n\n{}",
                                                                                                    doc.signature, doc.summary, doc.details
                                                                                                );
                                                                                                LspHoverInfo {
                                                                                                    contents: body.clone(),
                                                                                                    markdown: body,
                                                                                                    periscope_svg_uri: None,
                                                                                                    range_start_line: None,
                                                                                                    range_end_line: None,
                                                                                                }
                                                                                            })
                                                                                        })
                                                                                        .await
                                                                                        .ok()
                                                                                        .flatten();
                                                                                        if let Some(info) = info {
                                                                                            hover_card.set(HoverPeriscopeState {
                                                                                                open: true,
                                                                                                x,
                                                                                                y,
                                                                                                info,
                                                                                                color_swatch: None,
                                                                                            });
                                                                                        }
                                                                                    });
                                                                                })
                                                                                .on_hover_end(move || {
                                                                                    hover_card.update(|h| h.open = false);
                                                                                })
                                                                                .on_definition_request(
                                                                                    move |req: &EditorDefinitionRequest| {
                                                                                        if active_lang.get_untracked().as_str() != "typst" {
                                                                                            return;
                                                                                        }
                                                                                        match req.trigger {
                                                                                            EditorDefinitionTrigger::Hover => {
                                                                                                if let Some((lsp, uri)) = svc_def.with(|s| s.tinymist_lsp_handle()) {
                                                                                                    let req_id = req.id;
                                                                                                    let req_range = req.range;
                                                                                                    let line = req.position.line;
                                                                                                    let col = req.position.column;
                                                                                                    spawn(async move {
                                                                                                        let found = blocking(move || {
                                                                                                            ShellServices::query_lsp_definition(&lsp, &uri, line, col)
                                                                                                        })
                                                                                                        .await
                                                                                                        .ok()
                                                                                                        .flatten();
                                                                                                        if found.is_some()
                                                                                                            && let Some(api) = ed_for_def.api::<EditorApi>()
                                                                                                        {
                                                                                                            api.present_definition_link(req_id, req_range);
                                                                                                        }
                                                                                                    });
                                                                                                }
                                                                                            }
                                                                                            EditorDefinitionTrigger::Press
                                                                                            | EditorDefinitionTrigger::Key => {
                                                                                                run_go_to_definition_at(
                                                                                                    req.position.line,
                                                                                                    req.position.column,
                                                                                                );
                                                                                            }
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_code_action_request(
                                                                                    move |req: &EditorCodeActionRequest| {
                                                                                        let (x, y) = req.bounds.map_or((320.0, 160.0), |b| {
                                                                                            (b.page_bounds.origin.x.0, b.page_bounds.origin.y.0 + 22.0)
                                                                                        });
                                                                                        run_code_actions_at(req.range, x, y);
                                                                                    },
                                                                                )
                                                                                .diagnostics(move || {
                                                                                    let mut diags =
                                                                                        build_typst_editor_diagnostics(
                                                                                            &typst_live.get(),
                                                                                            active_lang.get().as_str(),
                                                                                        );
                                                                                    if spell_check_enabled.get() {
                                                                                        for iss in live_spell_issues.get() {
                                                                                            let mut d = EditorDiagnostic::default();
                                                                                            d.range = EditorRange::new(
                                                                                                EditorPosition::new(iss.line, iss.start_col),
                                                                                                EditorPosition::new(iss.line, iss.end_col),
                                                                                            );
                                                                                            d.severity = EditorDiagnosticSeverity::Hint;
                                                                                            let hint = if iss.suggestions.is_empty() {
                                                                                                format!("Spelling: \"{}\"", iss.word)
                                                                                            } else {
                                                                                                format!(
                                                                                                    "Spelling: \"{}\" (try: {})",
                                                                                                    iss.word,
                                                                                                    iss.suggestions
                                                                                                        .iter()
                                                                                                        .take(3)
                                                                                                        .cloned()
                                                                                                        .collect::<Vec<_>>()
                                                                                                        .join(", ")
                                                                                                )
                                                                                            };
                                                                                            d.message = SharedString::from(hint);
                                                                                            d.source = Some(SharedString::from("spellcheck"));
                                                                                            diags.push(d);
                                                                                        }
                                                                                    }
                                                                                    diags
                                                                                })
                                                                                .on_selection_change(
                                                                                    move |sels: &Vec<EditorSelection>| {
                                                                                        if let Some(api) = ed_for_sel.api::<EditorApi>() {
                                                                                            selected_text_sig.set(api.selected_text());
                                                                                        }
                                                                                        let mut lines: Vec<u32> = sels
                                                                                            .iter()
                                                                                            .map(|s| s.head.line)
                                                                                            .collect();
                                                                                        lines.sort_unstable();
                                                                                        lines.dedup();
                                                                                        if active_caret_lines.with_untracked(|cur| *cur != lines) {
                                                                                            active_caret_lines.set(lines);
                                                                                        }
                                                                                        if let Some(last) = sels.last() {
                                                                                            let line_1 = last.head.line.saturating_add(1);
                                                                                            if current_cursor_line.get_untracked() != line_1 {
                                                                                                current_cursor_line.set(line_1);
                                                                                            }
                                                                                        }
                                                                                        if suppress_editor_sync.get_untracked() {
                                                                                            suppress_editor_sync.set(false);
                                                                                            return;
                                                                                        }
                                                                                        if let Some(first) = sels.first()
                                                                                            && let Some(tid) = active_tab_id.get_untracked()
                                                                                            && preview_area.with_untracked(|p| {
                                                                                                p.active_source_id == Some(tid)
                                                                                                    && p.active_tab().is_some_and(|t| t.kind == PreviewKind::Typst)
                                                                                            })
                                                                                        {
                                                                                            if let Some(sess) = services.with(|s| s.get_in_process_typst_for_tab(tid.0))
                                                                                                && let Some(target) = sess.ide_jump_from_cursor(first.head.line, first.head.column)
                                                                                            {
                                                                                                let y = typst_live.with_untracked(|st| {
                                                                                                    compute_page_scroll_y_f32(
                                                                                                        &st.pages,
                                                                                                        target.page_index,
                                                                                                        target.y_pt,
                                                                                                        typst_zoom_f32.get_untracked(),
                                                                                                        typst_slide_mode.get_untracked(),
                                                                                                    )
                                                                                                });
                                                                                                preview_scroll_ref.scroll_to(
                                                                                                    nsh_core::geometry::point(px(0.0), px(y)),
                                                                                                    true,
                                                                                                );
                                                                                                preview_current_page.set(target.page_index);
                                                                                            } else if let Some(sync) = services.with(|s| s.tinymist_sync_for_tab(tid.0)) {
                                                                                                sync.sync_cursor_to_preview(
                                                                                                    first.head.line as usize,
                                                                                                    first.head.column as usize,
                                                                                                );
                                                                                            }
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_context_menu(
                                                                                    move |ev: &EditorContextMenuEvent| {
                                                                                        open_context_menu_at(
                                                                                            ev.x.0,
                                                                                            ev.y.0,
                                                                                            ev.position,
                                                                                        );
                                                                                    },
                                                                                )
                                                                                .on_focus(move || {
                                                                                    editor_focused.set(true);
                                                                                    editor_focus_rev.update(|r| {
                                                                                        *r = r.wrapping_add(1);
                                                                                    });
                                                                                })
                                                                                .on_blur(move || {
                                                                                    editor_focused.set(false);
                                                                                    editor_completion_open.set(false);
                                                                                })
                                                                                .on_completion_accept(
                                                                                    move |_: &nsh_base::editor::EditorCompletionAcceptEvent| {
                                                                                        editor_completion_open.set(false);
                                                                                    },
                                                                                )
                                                                                .on_completion_request(
                                                                                    move |req: &EditorCompletionRequest| {
                                                                                        if active_lang.get_untracked().as_str() != "typst" {
                                                                                            return;
                                                                                        }
                                                                                        let src = buffer_text.get_untracked();
                                                                                        let trigger_ch = req.character.as_deref();
                                                                                        let cursor_byte = utf16_pos_to_byte_offset(
                                                                                            &src,
                                                                                            req.position.line,
                                                                                            req.position.column,
                                                                                        );
                                                                                        let user_snips = svc_comp
                                                                                            .with(|s| s.user_typst_snippets.clone());
                                                                                        let mut instant_items =
                                                                                            build_typst_editor_completions(
                                                                                                &req.query,
                                                                                                trigger_ch,
                                                                                                &src,
                                                                                                cursor_byte,
                                                                                                &user_snips,
                                                                                            );
                                                                                        if !instant_items.is_empty() {
                                                                                            editor_completion_open.set(true);
                                                                                        }
                                                                                        let req_id = req.id;
                                                                                        let pos = req.position;
                                                                                        let has_lsp = svc_comp.with(|s| s.tinymist_lsp_handle());
                                                                                        if let Some(api) = ed_for_comp.api::<EditorApi>() {
                                                                                            api.present_completions(
                                                                                                req_id,
                                                                                                instant_items.clone(),
                                                                                                Some(has_lsp.is_some()),
                                                                                            );
                                                                                        }
                                                                                        if let Some((lsp, uri)) = has_lsp {
                                                                                            spawn(async move {
                                                                                                let lsp_res = blocking(move || {
                                                                                                    lsp.request_completions(
                                                                                                        &uri,
                                                                                                        pos.line,
                                                                                                        pos.column,
                                                                                                        Duration::from_millis(140),
                                                                                                    )
                                                                                                })
                                                                                                .await;
                                                                                                if let Ok(extra) = lsp_res
                                                                                                    && !extra.is_empty()
                                                                                                {
                                                                                                    let mut seen: std::collections::HashSet<String> =
                                                                                                        instant_items
                                                                                                            .iter()
                                                                                                            .map(|i| i.label.to_string())
                                                                                                            .collect();
                                                                                                    for item in extra.into_iter().take(24) {
                                                                                                        if seen.insert(item.label.clone()) {
                                                                                                            let mut ci = EditorCompletionItem::new(item.label.clone());
                                                                                                            ci.kind = Some(map_lsp_completion_kind(&item.kind));
                                                                                                            ci.detail = item.detail.map(SharedString::from);
                                                                                                            ci.documentation = item.documentation.map(SharedString::from);
                                                                                                            if item.insert_text != item.label {
                                                                                                                ci.insert_text = Some(SharedString::from(item.insert_text));
                                                                                                            }
                                                                                                            instant_items.push(ci);
                                                                                                        }
                                                                                                    }
                                                                                                    if let Some(api) = ed_for_comp.api::<EditorApi>() {
                                                                                                        api.present_completions(req_id, instant_items, Some(false));
                                                                                                    }
                                                                                                }
                                                                                            });
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_change(
                                                                                    move |next: &SharedString| {
                                                                                        let updated = next.to_string();
                                                                                        if updated != buffer_text.get_untracked() {
                                                                                            on_editor_text_changed(
                                                                                                updated,
                                                                                                "Edited",
                                                                                            );
                                                                                        }
                                                                                    },
                                                                                )
                                                                        },
                                                                    ))
                                                                    .child(when(
                                                                        move || {
                                                                            wb.with(|w| {
                                                                                w.active_tab()
                                                                                    .is_none()
                                                                            })
                                                                        },
                                                                        move || {
                                                                            view()
                                                                                .flex_1()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .gap_3()
                                                                                .child(
                                                                                    text("No open tabs in this workspace")
                                                                                        .text_sm()
                                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                                        .text_color(move || theme().foreground),
                                                                                )
                                                                                .child(
                                                                                    text("Create a zero-nagging persistent Buffer Note or open a file from Explorer.")
                                                                                        .text_xs()
                                                                                        .text_color(move || theme().muted_foreground),
                                                                                )
                                                                                .child(
                                                                                    view()
                                                                                        .flex_row()
                                                                                        .gap_2()
                                                                                        .child(action_button(
                                                                                            "+ New Buffer Note",
                                                                                            ButtonVariant::Primary,
                                                                                            move || {
                                                                                                dispatch(CommandId::NewBufferNote)
                                                                                            },
                                                                                        ))
                                                                                        .child(action_button(
                                                                                            "Open Start Page",
                                                                                            ButtonVariant::Secondary,
                                                                                            move || {
                                                                                                dispatch(CommandId::ToggleStartPage)
                                                                                            },
                                                                                        )),
                                                                                )
                                                                        },
                                                                    ))
                                                            },
                                                        ))
                                                        .child(when(
                                                            move || hex_mode.get(),
                                                            move || {
                                                                scroll().smooth_wheel(true).flex_1().child(
                                                                    view().p_4().child(
                                                                        text(move || {
                                                                            format_hex_dump(
                                                                                buffer_text
                                                                                    .get()
                                                                                    .as_bytes(),
                                                                                0,
                                                                                BytesPerRow::Sixteen,
                                                                            )
                                                                        })
                                                                        .text_xs()
                                                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                                                        .text_color(move || {
                                                                            theme().foreground
                                                                        }),
                                                                    ),
                                                                )
                                                            },
                                                        ))
                                                },
                                            ))
                                            // Unified Right-Side Tabbed Preview Area (`Ctrl+K V` / `Ctrl+Shift+V`)
                                            // Supports simultaneous Typst & Markdown preview tabs with 0ms switching.
                                            .child(when(
                                                move || {
                                                    !hex_mode.get()
                                                        && preview_area.with(|p| {
                                                            let Some(active) = p.active_tab()
                                                            else {
                                                                return false;
                                                            };
                                                            let hide_md = active.kind
                                                                == PreviewKind::Markdown
                                                                && md_mode.get()
                                                                    == MarkdownViewMode::SourceOnly;
                                                            let hide_typst = active.kind
                                                                == PreviewKind::Typst
                                                                && preview_layout_split.get()
                                                                    == PreviewLayoutSplit::EditorOnly;
                                                            !hide_md && !hide_typst
                                                        })
                                                },
                                                move || {
                                                    view()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex_col()
                                                        .border_l_1()
                                                        .border_color(move || theme().border)
                                                        // Active Markdown Preview Body
                                                        .child(when(
                                                            move || {
                                                                preview_area.with(|p| {
                                                                    p.active_tab().is_some_and(
                                                                        |t| {
                                                                            t.kind
                                                                                == PreviewKind::Markdown
                                                                        },
                                                                    )
                                                                })
                                                            },
                                                            move || {
                                                                markdown_preview_pane(
                                                                    preview_md_source,
                                                                    preview_md_prose,
                                                                    md_mode,
                                                                    move |idx, checked| {
                                                                        let target_id = preview_area
                                                                            .with_untracked(|p| {
                                                                                p.active_source_id
                                                                            });
                                                                        if target_id
                                                                            == active_tab_id
                                                                                .get_untracked()
                                                                        {
                                                                            let updated =
                                                                                toggle_markdown_task(
                                                                                    &buffer_text
                                                                                        .get_untracked(),
                                                                                    idx,
                                                                                    checked,
                                                                                );
                                                                            apply_buffer_edit(
                                                                                updated,
                                                                                "Toggled Markdown task",
                                                                            );
                                                                        } else if let Some(tid) =
                                                                            target_id
                                                                        {
                                                                            wb.update(|w| {
                                                                                if let Some(tab) = w
                                                                                    .tabs
                                                                                    .iter_mut()
                                                                                    .find(|t| {
                                                                                        t.id == tid
                                                                                    })
                                                                                {
                                                                                    tab.content = toggle_markdown_task(
                                                                                        &tab.content,
                                                                                        idx,
                                                                                        checked,
                                                                                    );
                                                                                    tab.dirty =
                                                                                        true;
                                                                                }
                                                                            });
                                                                            toast_status.set(
                                                                                SharedString::from(
                                                                                    "Toggled Markdown task",
                                                                                ),
                                                                            );
                                                                        }
                                                                    },
                                                                )
                                                            },
                                                        ))
                                                        // Active Typst Incremental Live Preview Body
                                                        .child(when(
                                                            move || {
                                                                preview_area.with(|p| {
                                                                    p.active_tab().is_some_and(
                                                                        |t| {
                                                                            t.kind
                                                                                == PreviewKind::Typst
                                                                        },
                                                                    )
                                                                })
                                                            },
                                                            move || {
                                                                let preview_sigs =
                                                                    make_preview_signals();
                                                                typst_live_preview_pane(
                                                                    preview_sigs,
                                                                    on_click_preview_sync,
                                                                    on_open_external_url,
                                                                    on_zoom_settled_preview,
                                                                    request_text_layers_for_active_preview,
                                                                    save_toolchain_paths,
                                                                    move || {
                                                                        dispatch(
                                                                            CommandId::ToggleSettingsModal,
                                                                        )
                                                                    },
                                                                )
                                                            },
                                                        ))
                                                },
                                            )),
                                    )
                                    // Collapsible Integrated Terminal Bottom Drawer (`Ctrl+\``)
                                    .child(when(
                                        move || terminal_open.get(),
                                        move || {
                                            let term_lines: String = svc_term.with(|svc| {
                                                (0..svc.terminal.rows())
                                                    .filter_map(|r| svc.terminal.row(r))
                                                    .map(|row| {
                                                        row.cells
                                                            .iter()
                                                            .map(|c| c.ch)
                                                            .collect::<String>()
                                                            .trim_end()
                                                            .to_owned()
                                                    })
                                                    .filter(|l| !l.is_empty())
                                                    .collect::<Vec<_>>()
                                                    .join("\n")
                                            });
                                            view()
                                                .h(px(150.0))
                                                .flex_col()
                                                .bg(move || theme().sidebar)
                                                .border_t_1()
                                                .border_color(move || theme().border)
                                                .child(
                                                    view()
                                                        .px(px(10.0))
                                                        .py(px(4.0))
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .border_b_1()
                                                        .border_color(move || theme().border)
                                                        .child(icon_view(Icon::Terminal, 13.0))
                                                        .child(
                                                            text("INTEGRATED TERMINAL (VT100 · OSC 133)")
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        )
                                                        .child(view().flex_1())
                                                        .child(action_button(
                                                            "Close",
                                                            ButtonVariant::Ghost,
                                                            move || terminal_open.set(false),
                                                        )),
                                                )
                                                .child(
                                                    scroll().smooth_wheel(true).flex_1().child(
                                                        view().p_3().child(
                                                            text(term_lines)
                                                                .text_xs()
                                                                .font_family(DEFAULT_CODE_FONT_STACK)
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                }),
                                                        ),
                                                    ),
                                                )
                                        },
                                    ))
                            },
                        )),
                ),
        )
        // 3. Bottom Status Bar (26px Regular density)
        .child(
            view()
                .h(px(metrics.status_bar_height))
                .px(px(8.0))
                .flex_row()
                .items_center()
                .gap_1()
                .bg(move || theme().sidebar)
                .border_t_1()
                .border_color(move || theme().border)
                .child(status_pill("Break", "Toggle Break Mode (Ctrl+.)", move || {
                    dispatch(CommandId::ToggleBreakMode);
                }))
                .child(status_pill(
                    move || {
                        if offline_mode.get() {
                            "Offline"
                        } else {
                            "Local"
                        }
                    },
                    "Toggle Air-Gapped Offline Mode",
                    move || dispatch(CommandId::ToggleOfflineMode),
                ))
                .child(pill_badge(move || {
                    if workspace_trusted.get() {
                        "Trusted"
                    } else {
                        "Restricted"
                    }
                }))
                .child(status_pill(
                    move || match input_profile.get() {
                        InputProfile::StandardVsCode => "VS Code",
                        InputProfile::VimLazyVim => "Vim / LazyVim",
                        InputProfile::Hybrid => "Hybrid",
                    },
                    "Switch Input Mode (VS Code / Vim-LazyVim / Hybrid)",
                    move || dispatch(CommandId::CycleInputProfile),
                ))
                .child(status_pill(
                    "Term",
                    "Toggle Integrated Terminal (Ctrl+`)",
                    move || dispatch(CommandId::ToggleTerminalDrawer),
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(100.0))
                        .overflow_hidden()
                        .child(
                            text(move || toast_status.get())
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                // Moved from Row (4) -> Bottom Status Bar (5): Typst Live Preview status, Paths & Untile
                .child(when(
                    move || {
                        !hex_mode.get()
                            && preview_area.with(|p| {
                                p.active_tab()
                                    .is_some_and(|t| t.kind == PreviewKind::Typst)
                            })
                    },
                    move || {
                        typst_bottom_status_strip(
                            make_preview_signals(),
                            copy_preview_selection,
                            move || {
                                active_panel.set(Some(SidePanel::TypstStudio));
                                typst_studio_tab.set(TypstStudioTab::Outline);
                            },
                            move || dispatch(CommandId::ToggleSettingsModal),
                            move || dispatch(CommandId::CloseActivePreviewTab),
                        )
                    },
                ))
                .child(when(
                    move || active_lang.get().as_str() == "typst",
                    move || {
                        status_pill(
                            move || {
                                if math_conceal_enabled.get() {
                                    "Math: ON"
                                } else {
                                    "Math: OFF"
                                }
                            },
                            "Toggle Inline Typst Math Concealment (Ctrl+Alt+S)",
                            move || dispatch(CommandId::TypstToggleMathConceal),
                        )
                    },
                ))
                .child(status_pill(
                    move || {
                        if word_wrap.get() {
                            "Wrap: ON"
                        } else {
                            "Wrap: OFF"
                        }
                    },
                    "Toggle Soft Word Wrap (Alt+Z)",
                    move || dispatch(CommandId::ToggleWordWrap),
                ))
                .child(status_pill(
                    move || {
                        if !spell_check_enabled.get() {
                            "Spell: OFF".to_owned()
                        } else {
                            let n = live_spell_issues.with(Vec::len);
                            if n == 0 {
                                "Spell: OK".to_owned()
                            } else {
                                format!("Spell: {n}")
                            }
                        }
                    },
                    "Toggle Offline Spell Check (F7)",
                    move || dispatch(CommandId::ToggleSpellCheck),
                ))
                .child(status_pill(
                    move || format!("{}%", typst_zoom.get()),
                    "Zoom Level (Ctrl+= / Ctrl+- / Ctrl+0 or Ctrl+Wheel)",
                    move || dispatch(CommandId::TypstPreviewZoomReset),
                ))
                .child(status_pill(
                    move || {
                        let sel = selection_stats.get();
                        if sel.chars > 0 {
                            format!("Sel: {}w · {}ch", sel.words, sel.chars)
                        } else {
                            doc_metrics.get().status_label()
                        }
                    },
                    "Document & Selection Word Count Summary (Ctrl+Shift+C)",
                    move || dispatch(CommandId::ToggleWordCountSummary),
                ))
                .child(status_pill(
                    move || active_lang.get(),
                    "Change Language Mode (Ctrl+K M)",
                    move || dispatch(CommandId::ChangeLanguageMode),
                ))
                .child(pill_badge("UTF-8")),
        )
        // 4. Floating Workspace Switcher Popover
        .child(when(
            move || ws_popover_open.get(),
            move || {
                let cx_pop = cx_for_ws_pop;
                view()
                    .absolute()
                    .left(px(40.0))
                    .top(px(metrics.title_bar_height + 4.0))
                    .w(px(260.0))
                    .p_3()
                    .gap_2()
                    .rounded(px(10.0))
                    .bg(move || theme().popover)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        text("Switch Workspace")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(each(
                        move || wb.with(|w| w.workspaces.clone()),
                        |ws| ws.id,
                        move |ws_sig, _idx| {
                            let id = ws_sig.get_untracked().id;
                            let cx_s = cx_pop;
                            button()
                                .on_press(move || {
                                    cx_s.wb.update(|w| w.switch_workspace(id));
                                    sync_active_tab_into_signals(&cx_s);
                                    ws_popover_open.set(false);
                                })
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .hover(|s| s.bg(move || theme().accent))
                                .child(pill_badge(move || ws_sig.get().badge))
                                .child(
                                    text(move || ws_sig.get().name)
                                        .text_xs()
                                        .text_color(move || theme().popover_foreground),
                                )
                                .child(view().flex_1())
                                .child(
                                    text(move || wb.with(|w| w.workspace_tab_count(id).to_string()))
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                        },
                    ))
                    .child(action_button("+ New Workspace", ButtonVariant::Secondary, move || {
                        dispatch(CommandId::NewWorkspace);
                    }))
            },
        ))
        // 5. Floating Document Word Count & Prose Readability Summary Popover
        .child(when(
            move || summary_open.get(),
            move || {
                view()
                    .absolute()
                    .right(px(12.0))
                    .bottom(px(metrics.status_bar_height + 8.0))
                    .w(px(300.0))
                    .p_3()
                    .gap_1()
                    .rounded(px(12.0))
                    .bg(move || theme().popover)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("Word Count, Selection & Prose Summary")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                    )
                    .child(when(
                        move || selection_stats.with(|s| s.chars > 0),
                        move || {
                            view()
                                .flex_col()
                                .gap_1()
                                .pb(px(4.0))
                                .mb(px(4.0))
                                .border_b_1()
                                .border_color(move || theme().border)
                                .child(summary_row("Selected Words", move || {
                                    selection_stats.get().words.to_string()
                                }))
                                .child(summary_row("Selected Characters", move || {
                                    selection_stats.get().chars.to_string()
                                }))
                                .child(summary_row("Selected Lines", move || {
                                    selection_stats.get().lines.to_string()
                                }))
                        },
                    ))
                    .child(summary_row("Words", move || {
                        doc_text_stats.get().words.to_string()
                    }))
                    .child(summary_row("Prose Words (Syntax-Aware)", move || {
                        prose_metrics.get().prose_words.to_string()
                    }))
                    .child(summary_row("Unique Words", move || {
                        doc_text_stats.get().unique_words.to_string()
                    }))
                    .child(summary_row("Characters", move || {
                        doc_metrics.get().chars.to_string()
                    }))
                    .child(summary_row("No Spaces", move || {
                        doc_metrics.get().chars_no_ws.to_string()
                    }))
                    .child(summary_row("Lines", move || {
                        doc_metrics.get().lines.to_string()
                    }))
                    .child(summary_row("Sentences", move || {
                        doc_text_stats.get().sentences.to_string()
                    }))
                    .child(summary_row("Paragraphs", move || {
                        doc_metrics.get().paragraphs.to_string()
                    }))
                    .child(summary_row("Reading Time (~238 wpm)", move || {
                        doc_metrics.get().reading_time_label()
                    }))
                    .child(summary_row("Speaking Time (~150 wpm)", move || {
                        let secs = doc_text_stats.get().speaking_seconds;
                        if secs < 60 {
                            format!("{secs}s")
                        } else {
                            format!("{}m {}s", secs / 60, secs % 60)
                        }
                    }))
                    .child(summary_row("Flesch Readability", move || {
                        prose_metrics
                            .get()
                            .flesch_reading_ease
                            .map_or_else(|| "N/A".to_owned(), |s| format!("{s:.1}"))
                    }))
                    .child(summary_row("Spelling Issues (F7)", move || {
                        if spell_check_enabled.get() {
                            live_spell_issues.with(Vec::len).to_string()
                        } else {
                            "Off".to_owned()
                        }
                    }))
                    .child(summary_row("Top Words", move || {
                        let top = doc_text_stats.get().top_words;
                        if top.is_empty() {
                            "None".to_owned()
                        } else {
                            top.into_iter()
                                .take(3)
                                .map(|(w, c)| format!("{w} ({c})"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        }
                    }))
            },
        ))
        // 6. Centered 560px No-Scrim Quick Commands Modal (`F2` / `Ctrl+Shift+P`)
        .child(when(
            move || quick_open.get(),
            move || {
                view()
                    .absolute()
                    .top(px(72.0))
                    .left_0()
                    .right_0()
                    .items_center()
                    .child(
                        view()
                            .w(px(560.0))
                            .rounded(px(12.0))
                            .bg(move || theme().popover)
                            .border_1()
                            .border_color(move || theme().border)
                            .flex_col()
                            .child(
                                view()
                                    .h(px(48.0))
                                    .px(px(12.0))
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .border_b_1()
                                    .border_color(move || theme().border)
                                    .child(icon_view(Icon::Zap, 16.0))
                                    .child(search_input_with_focus(
                                        "Command, `:42` line jump, `= 1920*9/16`, `emmet: ul>li*3`, or `sym: alpha`...",
                                        quick_query,
                                        true,
                                        move |q| {
                                            if q.trim().starts_with(':')
                                                && let Some((line, col)) = parse_go_to_line_query(q)
                                            {
                                                quick_open.set(false);
                                                jump_to_line_col(line, col);
                                            } else if let Some(ev) = eval_quick_input(q) {
                                                let mut next = buffer_text.get_untracked();
                                                if !next.is_empty() && !next.ends_with('\n') {
                                                    next.push('\n');
                                                }
                                                next.push_str(&ev.output);
                                                quick_open.set(false);
                                                apply_buffer_edit(next, "Inserted quick result");
                                            } else if let Some(first) = filter_commands(q).first() {
                                                quick_open.set(false);
                                                dispatch(first.id);
                                            }
                                        },
                                    )),
                            )
                            .child(when(
                                move || eval_quick_input(&quick_query.get()).is_some(),
                                move || {
                                    view()
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .bg(move || theme().accent)
                                        .child(pill_badge(move || {
                                            eval_quick_input(&quick_query.get())
                                                .map_or("", |e| e.badge)
                                        }))
                                        .child(
                                            text(move || {
                                                eval_quick_input(&quick_query.get())
                                                    .map_or_else(String::new, |e| e.output)
                                            })
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().accent_foreground),
                                        )
                                },
                            ))
                            .child(view().p_2().gap_1().child(each(
                                move || {
                                    filter_commands(&quick_query.get())
                                        .into_iter()
                                        .take(9)
                                        .collect::<Vec<_>>()
                                },
                                |cmd| cmd.title,
                                move |cmd, _idx| {
                                    let cmd_id = cmd.get_untracked().id;
                                    button()
                                        .on_press(move || {
                                            quick_open.set(false);
                                            dispatch(cmd_id);
                                        })
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            text(move || cmd.get().category)
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(
                                            text(move || cmd.get().title)
                                                .text_sm()
                                                .text_color(move || theme().popover_foreground),
                                        )
                                        .child(view().flex_1())
                                        .child(when(
                                            move || !cmd.get().shortcut.is_empty(),
                                            move || keycap(move || cmd.get().shortcut),
                                        ))
                                },
                            ))),
                    )
            },
        ))
        // 6b. Go to Line / Column Modal (`Ctrl+G`)
        .child(when(
            move || go_to_line_open.get(),
            move || {
                view()
                    .test_id("go-to-line-modal")
                    .absolute()
                    .top(px(72.0))
                    .left_0()
                    .right_0()
                    .items_center()
                    .child(
                        view()
                            .w(px(420.0))
                            .p_3()
                            .gap_2()
                            .rounded(px(12.0))
                            .bg(move || theme().popover)
                            .border_1()
                            .border_color(move || theme().border)
                            .flex_col()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text("Go to Line / Column (Ctrl+G)")
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(view().flex_1())
                                    .child(
                                        text(move || {
                                            format!(
                                                "1..={}",
                                                doc_metrics.get().lines.max(1)
                                            )
                                        })
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(search_input_with_focus(
                                "Type line[:col] (e.g. 42 or 12:8) and press Enter...",
                                go_to_line_query,
                                true,
                                move |q| {
                                    if let Some((line, col)) = parse_go_to_line_query(q) {
                                        go_to_line_open.set(false);
                                        jump_to_line_col(line, col);
                                    } else {
                                        toast_status.set(SharedString::from(
                                            "Enter a line number like 10 or 10:5",
                                        ));
                                    }
                                },
                            )),
                    )
            },
        ))
        // 6c. Editor Right-Click Context Menu (`on_context_menu` & `Shift+F10`)
        .child(when(
            move || context_menu.with(|m| m.open),
            move || {
                editor_context_menu_view(
                    context_menu,
                    handle_context_menu_action,
                    move || context_menu.update(|m| m.open = false),
                )
            },
        ))
        // 7. Settings Modal (Appearance / Themes, Typst & Tinymist Paths, Experience & Smooth Scroll)
        .child(when(
            move || settings_open.get(),
            move || {
                settings_modal_with_experience(
                    family_idx,
                    dark_mode,
                    move |idx| {
                        family_idx.set(idx % FAMILIES.len());
                        apply_current_theme();
                        let label = FAMILIES[idx % FAMILIES.len()].label;
                        toast_status.set(SharedString::from(format!("Theme: {label}")));
                    },
                    move || dispatch(CommandId::ToggleAppearance),
                    typst_path_input,
                    tinymist_path_input,
                    typst_icon_size_px,
                    typst_live,
                    move || dispatch(CommandId::DecreaseTypstIconSize),
                    move || dispatch(CommandId::ResetTypstIconSize),
                    move || dispatch(CommandId::IncreaseTypstIconSize),
                    save_toolchain_paths,
                    auto_detect_toolchain_paths,
                    move || settings_open.set(false),
                    Some(typst_experience),
                    save_typst_experience,
                )
            },
        ))
        // 7a0. Interactive Export Modal (PDF/A, PDF/UA, PNG/SVG merged, HTML, DOCX, LaTeX, Bundle, PDFPC)
        .child(when(
            move || export_modal.with(|m| m.open),
            move || {
                export_modal_view(
                    export_modal,
                    move |action: TypstExportAction, options: ExportOptions| {
                        export_modal.update(|m| m.open = false);
                        let src = buffer_text.get_untracked();
                        let title = wb.with_untracked(|w| {
                            w.active_tab()
                                .map_or_else(|| "paper.typ".to_owned(), |t| t.title.clone())
                        });
                        let stem = std::path::Path::new(&title)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("document");
                        let ppi = services.with(|s| s.user_settings.typst_preview_ppi);
                        let fmt = action.to_export_format(ppi, &options);
                        let suffix = action.output_filename_suffix(options.merged);
                        let out_path = services
                            .with(|s| s.workspace_root.join("exports").join(format!("{stem}{suffix}")));
                        let res = services.with_mut(|mut s| {
                            s.export_typst_with_options(&src, fmt, &options, &out_path)
                        });
                        match res {
                            Ok(saved) => toast_status.set(SharedString::from(format!(
                                "Exported {} -> {}",
                                action.label(),
                                saved
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("output")
                            ))),
                            Err(err) => {
                                toast_status.set(SharedString::from(format!("Export failed: {err}")))
                            }
                        }
                    },
                    move || export_modal.update(|m| m.open = false),
                )
            },
        ))
        // 7a1. Interactive Matrix Generator Modal (`Ctrl+Alt+M`)
        .child(when(
            move || matrix_modal.with(|m| m.open),
            move || {
                matrix_modal_view(
                    matrix_modal,
                    move |snippet| {
                        matrix_modal.update(|m| m.open = false);
                        if let Some(api) = editor_ref.api::<EditorApi>() {
                            let sel = api
                                .selections()
                                .last()
                                .copied()
                                .unwrap_or_else(|| EditorSelection::caret(EditorPosition::default()));
                            let (s, e) = if sel.anchor <= sel.head {
                                (sel.anchor, sel.head)
                            } else {
                                (sel.head, sel.anchor)
                            };
                            expand_and_start_snippet(
                                EditorRange::new(s, e),
                                &snippet,
                                "Inserted Typst matrix",
                            );
                        } else {
                            insert_snippet_at_caret(snippet, "Inserted Typst matrix");
                        }
                    },
                    move || matrix_modal.update(|m| m.open = false),
                )
            },
        ))
        // 7a2. Periscope Hover Card
        .child(when(
            move || hover_card.with(|h| h.open),
            move || hover_periscope_card(hover_card, move || hover_card.update(|h| h.open = false)),
        ))
        // 7a3. Code Actions Popover (`Ctrl+.`)
        .child(when(
            move || code_actions_state.with(|c| c.open),
            move || {
                code_actions_popover(
                    code_actions_state,
                    apply_lsp_code_action,
                    move || code_actions_state.update(|c| c.open = false),
                )
            },
        ))
        // 7a3b. Rename Symbol Modal (`Shift+F2` -> `textDocument/rename`)
        .child(when(
            move || rename_symbol_modal.with(|r| r.open),
            move || {
                rename_symbol_modal_view(
                    rename_symbol_modal,
                    move |new_name: String| {
                        let (line, col) = rename_symbol_modal.with_untracked(|r| (r.line, r.col));
                        rename_symbol_modal.update(|r| r.open = false);
                        let src = buffer_text.get_untracked();
                        let lsp_opt = services.with(|s| s.tinymist_lsp_handle());
                        let active_uri = lsp_opt
                            .as_ref()
                            .map(|(_, u)| u.clone())
                            .unwrap_or_else(|| "file:///paper.typ".to_owned());
                        spawn(async move {
                            let ws_edits = blocking(move || {
                                let (lsp_ref, uri) = match lsp_opt.as_ref() {
                                    Some((l, u)) => (Some(l), u.as_str()),
                                    None => (None, "file:///paper.typ"),
                                };
                                ShellServices::query_lsp_rename(
                                    lsp_ref, uri, &src, line, col, &new_name,
                                )
                            })
                            .await
                            .unwrap_or_default();
                            if ws_edits.is_empty() {
                                toast_status.set(SharedString::from("Rename returned no edits"));
                                return;
                            }
                            let mut total_edits = 0usize;
                            let mut files_touched = 0usize;
                            for (uri, edits) in ws_edits {
                                total_edits += edits.len();
                                if uri == active_uri {
                                    let current = buffer_text.get_untracked();
                                    let updated = apply_lsp_text_edits(&current, &edits);
                                    if updated != current {
                                        apply_buffer_edit(updated, "Renamed symbol");
                                        files_touched += 1;
                                    }
                                } else if let Some(fp) = parse_file_uri(&uri)
                                    && let Ok(raw) = std::fs::read_to_string(&fp)
                                {
                                    let updated = apply_lsp_text_edits(&raw, &edits);
                                    if updated != raw && std::fs::write(&fp, &updated).is_ok() {
                                        files_touched += 1;
                                    }
                                }
                            }
                            toast_status.set(SharedString::from(format!(
                                "Renamed symbol: {total_edits} edit(s) across {files_touched} file(s)"
                            )));
                        });
                    },
                    move || rename_symbol_modal.update(|r| r.open = false),
                )
            },
        ))
        // 7a3c. Find All References Popover (`Shift+F12` -> `textDocument/references`)
        .child(when(
            move || references_popover.with(|r| r.open),
            move || {
                references_popover_view(
                    references_popover,
                    move |item: ReferenceItem| {
                        references_popover.update(|r| r.open = false);
                        if let Some(fp) = item.filepath {
                            let active_path = wb.with_untracked(|w| {
                                w.active_tab().and_then(|t| match &t.kind {
                                    TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                                    _ => None,
                                })
                            });
                            if active_path.as_deref() != Some(fp.as_path()) && fp.is_file() {
                                let _ = open_local_path(fp);
                            }
                        }
                        jump_to_line_col(item.line, item.col);
                    },
                    move || references_popover.update(|r| r.open = false),
                )
            },
        ))
        // 7a3d. Signature Help Parameter Tooltip (`(...)` / `Ctrl+Shift+Space`)
        .child(when(
            move || signature_help_state.with(|s| s.open),
            move || {
                signature_help_tooltip_view(signature_help_state, move || {
                    signature_help_state.update(|s| s.open = false);
                })
            },
        ))
        // 7a3e. Interactive Typst Color Picker Popover (`rgb`/`luma`/`oklch`)
        .child(when(
            move || color_picker_state.with(|c| c.open),
            move || {
                color_picker_popover_view(
                    color_picker_state,
                    move |byte_start: usize, byte_end: usize, replacement: String| {
                        color_picker_state.update(|c| c.open = false);
                        let src = buffer_text.get_untracked();
                        if byte_start <= byte_end
                            && byte_end <= src.len()
                            && src.is_char_boundary(byte_start)
                            && src.is_char_boundary(byte_end)
                        {
                            let mut next = String::with_capacity(
                                src.len() - (byte_end - byte_start) + replacement.len(),
                            );
                            next.push_str(&src[..byte_start]);
                            next.push_str(&replacement);
                            next.push_str(&src[byte_end..]);
                            apply_buffer_edit(next, "Updated Typst color literal");
                        }
                    },
                    move || color_picker_state.update(|c| c.open = false),
                )
            },
        ))
        // 7a4. Review Comment Composer Modal
        .child(when(
            move || comment_composer.with(|c| c.open),
            move || {
                review_comment_composer_modal(
                    comment_composer,
                    move |submitted: CommentComposerState| {
                        comment_composer.update(|c| c.open = false);
                        let body = submitted.body.trim().to_owned();
                        if body.is_empty() {
                            return;
                        }
                        if let Some(reply_id) = submitted.reply_to_comment_id {
                            let author = if submitted.author.trim().is_empty() {
                                "Author".to_owned()
                            } else {
                                submitted.author.trim().to_owned()
                            };
                            services.with_mut(|mut s| {
                                s.review_comments.add_reply(&reply_id, author, body);
                                let _ = s.review_comments.save(&s.workspace_root);
                            });
                            refresh_review_and_snapshots();
                            toast_status.set(SharedString::from("Added reply to review comment"));
                        } else {
                            services.with_mut(|mut s| {
                                s.add_review_comment(
                                    &submitted.file_key,
                                    submitted.start_line,
                                    submitted.start_col,
                                    submitted.end_line,
                                    submitted.end_col,
                                    &submitted.quote,
                                    &body,
                                );
                            });
                            refresh_review_and_snapshots();
                            toast_status.set(SharedString::from("Added review comment"));
                        }
                    },
                    move || comment_composer.update(|c| c.open = false),
                )
            },
        ))
        // 7a5. Full-Screen Typst Presentation Overlay (`Shift+F5`)
        .child(when(
            move || presentation_state.with(|p| p.open),
            move || {
                typst_presentation_overlay(
                    typst_live,
                    presentation_state,
                    typst_preview_dark,
                    preserve_images_in_dark,
                    move || {
                        presentation_state.update(|p| p.speaker_open = !p.speaker_open);
                    },
                    move || {
                        presentation_state.update(PresentationState::stop);
                    },
                )
            },
        ))
        // 7a6. Detached Pop-Out Typst Preview Window (Multi-Monitor Support)
        .child(
            desktop_window()
                .open(move || preview_popout_open.get())
                .title("Ecclesia — Typst Live Preview")
                .on_close_press(move |_| preview_popout_open.set(false))
                .on_open_change(move |ev| {
                    if !ev.open {
                        preview_popout_open.set(false);
                    }
                })
                .content(move || {
                    typst_popout_window_view(
                        make_preview_signals(),
                        move || dispatch(CommandId::ToggleTypstPreviewDarkMode),
                        move || dispatch(CommandId::TypstPreviewFitWidth),
                        move || dispatch(CommandId::TypstPreviewFitPage),
                        move || dispatch(CommandId::TypstPresentMode),
                        trigger_typst_compile,
                        on_click_preview_sync,
                        request_text_layers_for_active_preview,
                        save_toolchain_paths,
                        move || dispatch(CommandId::ToggleSettingsModal),
                    )
                }),
        )
        // 7a7. Detached Presentation Speaker Notes Window
        .child(
            desktop_window()
                .open(move || presentation_state.with(|p| p.open && p.speaker_open))
                .title("Ecclesia — Presentation Speaker Notes")
                .on_close_press(move |_| {
                    presentation_state.update(|p| p.speaker_open = false);
                })
                .on_open_change(move |ev| {
                    if !ev.open {
                        presentation_state.update(|p| p.speaker_open = false);
                    }
                })
                .content(move || {
                    typst_speaker_window_view(
                        typst_live,
                        presentation_state,
                        typst_preview_dark,
                        preserve_images_in_dark,
                        move || {
                            presentation_state.update(|p| p.speaker_open = false);
                        },
                    )
                }),
        )
        // 7a. Native Drag-and-Drop Overlay Banner (Files & Folders)
        .child(when(
            move || file_drag_active.get(),
            move || {
                view()
                    .absolute()
                    .top(px(48.0))
                    .left_0()
                    .right_0()
                    .items_center()
                    .child(
                        view()
                            .px(px(18.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .bg(move || theme().popover)
                            .border_2()
                            .border_color(move || theme().primary)
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(icon_view(Icon::Folder, 16.0))
                            .child(
                                text("Drop files to open in tabs, or drop a folder to open in the Explorer sidebar")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().popover_foreground),
                            ),
                    )
            },
        ))
        // 7b. Typst Command Autocomplete & Live Documentation Popup (`Ctrl+Space`)
        .child(when(
            move || typst_assist.with(|a| a.open),
            move || {
                typst_assist_popup(
                    typst_assist,
                    move |snippet| {
                        typst_assist.update(|a| a.open = false);
                        insert_snippet_at_caret(snippet, "Inserted Typst command");
                    },
                    move || typst_assist.update(|a| a.open = false),
                )
            },
        ))
        // 8. Break Mode Pause Veil (`Ctrl+K Z`)
        .child(when(
            move || chord_pending.get(),
            move || shortcuts::chord_key_bindings_view(chord_pending, dispatch),
        ))
        .child(when(
            move || break_mode.get(),
            move || {
                view()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .bg(move || theme().background)
                    .child(icon_view(Icon::Pause, 32.0))
                    .child(
                        text("Break Mode — Take a breath")
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(action_button(
                        "Resume Editing (Ctrl+.)",
                        ButtonVariant::Primary,
                        move || break_mode.set(false),
                    ))
            },
        ))
}

fn rail_button(
    active: Signal<Option<SidePanel>>,
    panel: SidePanel,
    icon: Icon,
) -> impl IntoElement {
    rail_icon_button(
        icon,
        panel.label(),
        move || active.get() == Some(panel),
        move || {
            active.update(|cur| {
                if *cur == Some(panel) {
                    *cur = None;
                } else {
                    *cur = Some(panel);
                }
            });
        },
    )
}

fn summary_row(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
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
                .text_color(move || theme().popover_foreground),
        )
}

fn write_file_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("buffer");
    let tmp = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    if let Err(rename_err) = std::fs::rename(&tmp, path) {
        let fallback = std::fs::write(path, bytes);
        let _ = std::fs::remove_file(&tmp);
        fallback.map_err(|_| rename_err)?;
    }
    Ok(())
}

fn map_lsp_completion_kind(kind: &str) -> EditorCompletionKind {
    match kind {
        "function" | "fn" | "math" => EditorCompletionKind::Function,
        "keyword" | "kw" | "rule" => EditorCompletionKind::Keyword,
        "snippet" | "snip" => EditorCompletionKind::Snippet,
        "module" | "pkg" => EditorCompletionKind::Module,
        "variable" | "var" => EditorCompletionKind::Variable,
        "constant" | "sym" => EditorCompletionKind::Constant,
        "property" | "field" => EditorCompletionKind::Property,
        _ => EditorCompletionKind::Text,
    }
}

fn build_typst_editor_completions(
    query: &str,
    trigger: Option<&str>,
    source: &str,
    cursor_byte: usize,
    user_snippets: &[OwnedTypstSnippet],
) -> Vec<EditorCompletionItem> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // 1. `@` reference completions from document `<label>` definitions
    if trigger == Some("@") || query.starts_with('@') {
        let q = query.trim_start_matches('@').to_ascii_lowercase();
        let labels = extract_typst_labels(source);
        for def in labels.definitions {
            if q.is_empty() || def.name.to_ascii_lowercase().contains(&q) {
                let label = format!("@{}", def.name);
                if seen.insert(label.clone()) {
                    let mut item = EditorCompletionItem::new(label);
                    item.kind = Some(EditorCompletionKind::Reference);
                    item.detail =
                        Some(SharedString::from(format!("label (line {})", def.line + 1)));
                    item.documentation = Some(SharedString::from(format!(
                        "Cross-reference to `<{}>` defined on line {}.",
                        def.name,
                        def.line + 1
                    )));
                    item.insert_text = Some(SharedString::from(if trigger == Some("@") {
                        def.name
                    } else {
                        format!("@{}", def.name)
                    }));
                    out.push(item);
                }
            }
        }
    }

    // 2. Context-aware TypstSnippets & workspace `.code-snippets` via NSH 0.8.0 native
    //    `EditorCompletionKind::Snippet` expansion with Tab/Shift+Tab placeholder walking.
    let trimmed = query.trim_start_matches('#');
    let cursor_ctx = detect_typst_context(source, cursor_byte);
    for snippet in match_typst_snippets(trimmed, cursor_ctx, user_snippets, 12) {
        let Some(primary_trigger) = snippet.triggers.first() else {
            continue;
        };
        let label = primary_trigger.clone();
        if seen.insert(label.clone()) {
            let mut item = EditorCompletionItem::new(label);
            item.kind = Some(EditorCompletionKind::Snippet);
            item.detail = Some(SharedString::from(format!(
                "{} · {}",
                snippet.category, snippet.description
            )));
            item.documentation = Some(SharedString::from(format!(
                "{}\n\nTriggers: {}\n\nSnippet:\n```typst\n{}\n```",
                snippet.description,
                snippet.triggers.join(", "),
                snippet.body
            )));
            item.insert_text = Some(SharedString::from(snippet.body));
            item.filter_text = Some(SharedString::from(snippet.triggers.join(" ")));
            out.push(item);
        }
    }

    // 3. Built-in 125-command Typst function/rule catalog with full signatures & popup docs
    for doc in complete_typst_prefix(trimmed, 24) {
        if seen.insert(doc.name.to_owned()) {
            let mut item = EditorCompletionItem::new(doc.name);
            item.kind = Some(map_lsp_completion_kind(doc.kind));
            item.detail = Some(SharedString::from(doc.signature));
            item.documentation = Some(SharedString::from(format!(
                "{}\n\n{}\n\nExample:\n{}",
                doc.summary, doc.details, doc.example
            )));
            let insert = if trigger == Some("#") {
                doc.insert_text
                    .strip_prefix('#')
                    .unwrap_or(doc.insert_text)
                    .to_owned()
            } else {
                doc.insert_text.to_owned()
            };
            item.insert_text = Some(SharedString::from(insert));
            item.filter_text = Some(SharedString::from(doc.name.trim_start_matches('#')));
            out.push(item);
        }
    }

    // 3. Math & Typst symbol catalog (340 symbols) when typing math identifiers or after `.`
    if !trimmed.is_empty() || trigger == Some(".") {
        for sym in search_symbols(trimmed, 16) {
            if seen.insert(sym.typst_name.to_owned()) {
                let mut item = EditorCompletionItem::new(sym.typst_name);
                item.kind = Some(EditorCompletionKind::Constant);
                item.detail = Some(SharedString::from(format!(
                    "{}  ({})",
                    sym.unicode,
                    sym.category.ui_category()
                )));
                item.documentation = Some(SharedString::from(format!(
                    "Symbol {} — {}\nCategory: {}\nTypst identifier: `{}`",
                    sym.unicode,
                    sym.description,
                    sym.category.ui_category(),
                    sym.typst_name
                )));
                out.push(item);
            }
        }
    }

    out
}

fn build_typst_editor_diagnostics(
    live: &TypstLiveState,
    active_lang: &str,
) -> Vec<EditorDiagnostic> {
    if active_lang != "typst" {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line_str in &live.diagnostic_lines {
        let severity = if line_str.starts_with("[Warning]") {
            EditorDiagnosticSeverity::Warning
        } else if line_str.starts_with("[Hint]") {
            EditorDiagnosticSeverity::Hint
        } else {
            EditorDiagnosticSeverity::Error
        };
        let (line_idx, col_idx) = parse_diag_line_col(line_str).unwrap_or((0, 0));
        let mut diag = EditorDiagnostic::default();
        diag.range = EditorRange::new(
            EditorPosition::new(line_idx, col_idx),
            EditorPosition::new(line_idx, col_idx.saturating_add(1)),
        );
        diag.severity = severity;
        diag.message = SharedString::from(line_str.clone());
        diag.source = Some(SharedString::from("tinymist"));
        out.push(diag);
    }
    out
}

fn parse_diag_line_col(line_str: &str) -> Option<(u32, u32)> {
    let idx = line_str.find("] L")?;
    let rest = &line_str[idx + 3..];
    let token = rest.split_whitespace().next()?;
    let (l, c) = token.split_once(':')?;
    let line = l.parse::<u32>().ok()?.saturating_sub(1);
    let col = c.parse::<u32>().ok()?.saturating_sub(1);
    Some((line, col))
}

fn utf16_pos_to_byte_offset(text: &str, target_line: u32, target_col_u16: u32) -> usize {
    let mut line = 0_u32;
    let mut col_u16 = 0_u32;
    for (byte_idx, ch) in text.char_indices() {
        if line == target_line && col_u16 >= target_col_u16 {
            return byte_idx;
        }
        if ch == '\n' {
            if line == target_line {
                return byte_idx;
            }
            line = line.saturating_add(1);
            col_u16 = 0;
        } else if line == target_line {
            col_u16 = col_u16.saturating_add(ch.len_utf16() as u32);
        }
    }
    text.len()
}

fn byte_offset_to_utf16_pos(text: &str, target_byte: usize) -> EditorPosition {
    let clamped = target_byte.min(text.len());
    let mut line = 0_u32;
    let mut col_u16 = 0_u32;
    for (byte_idx, ch) in text.char_indices() {
        if byte_idx >= clamped {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            col_u16 = 0;
        } else {
            col_u16 = col_u16.saturating_add(ch.len_utf16() as u32);
        }
    }
    EditorPosition::new(line, col_u16)
}

fn extract_word_around_byte(text: &str, byte_offset: usize) -> String {
    let bytes = text.as_bytes();
    let clamped = byte_offset.min(bytes.len());
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.';
    let mut start = clamped;
    while start > 0 && is_ident(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = clamped;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    text.get(start..end).unwrap_or("").to_owned()
}

#[allow(clippy::too_many_arguments)]
fn build_typst_editor_decorations(
    source: &str,
    active_lang: &str,
    conceal_enabled: bool,
    conceal_mode_str: &str,
    caret_lines: &[u32],
    review_comments: &[ReviewComment],
    inlay_hints: &[LspInlayHint],
    semantic_tokens: &[LspSemanticToken],
) -> Vec<EditorDecoration> {
    let mut out = Vec::new();

    if active_lang == "typst" && source.len() <= 250_000 {
        if conceal_enabled {
            let mode = match conceal_mode_str.trim().to_ascii_lowercase().as_str() {
                "off" => MathConcealMode::Off,
                "basic" => MathConcealMode::Basic,
                "medium" => MathConcealMode::Medium,
                _ => MathConcealMode::Complex,
            };
            let cfg = MathConcealConfig {
                enabled: true,
                mode,
                reveal_offset: 0,
                ..MathConcealConfig::default()
            };
            let all_spans = compute_math_conceals(source, &cfg);
            let caret_ranges: Vec<(u32, u32)> = caret_lines.iter().map(|&l| (l, l)).collect();
            let visible_spans = filter_conceals_for_active_lines(&all_spans, &caret_ranges, 0);
            for span in visible_spans.into_iter().take(600) {
                let mut dec = EditorDecoration::default();
                dec.range = EditorRange::new(
                    EditorPosition::new(span.line, span.start_col_utf16),
                    EditorPosition::new(span.line, span.end_col_utf16),
                );
                dec.label = Some(SharedString::from(span.replacement));
                dec.font_family = Some(SharedString::from(DEFAULT_MATH_FONT_STACK));
                dec.token = Some(match span.style {
                    MathSpanStyle::Normal => EditorToken::Keyword,
                    MathSpanStyle::Superscript | MathSpanStyle::Subscript => EditorToken::Number,
                    MathSpanStyle::SpacePill => EditorToken::Attr,
                    MathSpanStyle::Hidden => EditorToken::Comment,
                });
                out.push(dec);
            }
        }

        // Inline color literal swatches for `rgb(...)`, `luma(...)`, `oklch(...)` (clickable!)
        for sw in extract_typst_color_swatches(source).into_iter().take(64) {
            let mut dec = EditorDecoration::default();
            dec.range = EditorRange::new(
                EditorPosition::new(sw.line, sw.start_col_utf16),
                EditorPosition::new(sw.line, sw.end_col_utf16),
            );
            dec.class = Some(SharedString::from(format!(
                "bg-[#{:02x}{:02x}{:02x}]/30 rounded-sm",
                sw.r, sw.g, sw.b
            )));
            out.push(dec);
        }

        // Tinymist LSP Semantic Tokens mapped onto native NSH `EditorToken` highlights
        for tok in semantic_tokens.iter().take(800) {
            if tok.length == 0 {
                continue;
            }
            let mut dec = EditorDecoration::default();
            dec.range = EditorRange::new(
                EditorPosition::new(tok.line, tok.start_col),
                EditorPosition::new(tok.line, tok.start_col.saturating_add(tok.length)),
            );
            dec.token = Some(map_lsp_semantic_token_type(tok.token_type));
            out.push(dec);
        }

        // Tinymist LSP Inlay Hints (parameter / type annotations attached cleanly without hiding
        // characters; auto-reveals raw source when the caret touches the line)
        if !inlay_hints.is_empty() {
            let lines_vec: Vec<&str> = source.lines().collect();
            for hint in inlay_hints.iter().take(128) {
                if hint.label.trim().is_empty() || caret_lines.contains(&hint.line) {
                    continue;
                }
                let Some(line_str) = lines_vec.get(hint.line as usize) else {
                    continue;
                };
                let line_u16_len = line_str.encode_utf16().count() as u32;
                if line_u16_len == 0 {
                    continue;
                }
                let anchor_col = hint.col.min(line_u16_len.saturating_sub(1));
                let anchor_byte_start = utf16_col_to_line_byte(line_str, anchor_col);
                let Some(ch) = line_str[anchor_byte_start..].chars().next() else {
                    continue;
                };
                let ch_u16 = ch.len_utf16() as u32;
                let display = if hint.kind == Some(2) {
                    format!("{}{}", hint.label.trim(), ch)
                } else {
                    format!("{ch} {}", hint.label.trim())
                };
                let mut dec = EditorDecoration::default();
                dec.range = EditorRange::new(
                    EditorPosition::new(hint.line, anchor_col),
                    EditorPosition::new(hint.line, anchor_col.saturating_add(ch_u16)),
                );
                dec.label = Some(SharedString::from(display));
                dec.label_class = Some(SharedString::from("text-xs opacity-70 rounded px-1"));
                dec.token = Some(EditorToken::Comment);
                out.push(dec);
            }
        }
    }

    // Inline review comment yellow highlight + gutter mark
    for comment in review_comments.iter().filter(|c| !c.resolved).take(128) {
        let mut dec = EditorDecoration::default();
        dec.range = EditorRange::new(
            EditorPosition::new(comment.start_line, comment.start_col),
            EditorPosition::new(
                comment.end_line.max(comment.start_line),
                comment.end_col.max(comment.start_col.saturating_add(1)),
            ),
        );
        dec.class = Some(SharedString::from("bg-amber-500/20"));
        let mut gutter = EditorGutterMark::default();
        gutter.class = Some(SharedString::from("bg-amber-400"));
        dec.gutter = Some(gutter);
        out.push(dec);
    }

    out
}

fn map_lsp_semantic_token_type(token_type: u32) -> EditorToken {
    match token_type {
        0 => EditorToken::Comment,
        1 => EditorToken::String,
        2 | 3 => EditorToken::Keyword,
        4 => EditorToken::Number,
        5 => EditorToken::Title,
        6 => EditorToken::Attr,
        7 => EditorToken::Built,
        _ => EditorToken::Attr,
    }
}

fn utf16_col_to_line_byte(line: &str, col_utf16: u32) -> usize {
    let mut acc = 0u32;
    for (idx, ch) in line.char_indices() {
        if acc >= col_utf16 {
            return idx;
        }
        acc += ch.len_utf16() as u32;
    }
    line.len()
}

fn open_url_in_os_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
}

/// Builds NSH 0.8.0 inter-line `EditorBlock` view zones for inline Typst compiler error lenses
/// and unresolved review comment cards directly beneath their anchored source lines.
fn build_typst_editor_blocks(
    live: &TypstLiveState,
    active_lang: &str,
    review_comments: &[ReviewComment],
) -> Vec<EditorBlock> {
    let mut blocks = Vec::new();

    if active_lang == "typst" {
        let mut seen_diag_lines = HashSet::<u32>::new();
        for (idx, line_str) in live.diagnostic_lines.iter().enumerate() {
            if blocks.len() >= 16 {
                break;
            }
            if line_str.starts_with("[Hint]") {
                continue;
            }
            if let Some((line_idx, _col)) = parse_diag_line_col(line_str)
                && seen_diag_lines.insert(line_idx)
            {
                blocks.push(EditorBlock::below(
                    format!("diag:{idx}"),
                    line_idx,
                    px(26.0),
                ));
            }
        }
    }

    for comment in review_comments.iter().filter(|c| !c.resolved).take(32) {
        blocks.push(EditorBlock::below(
            format!("comment:{}", comment.id),
            comment.end_line.max(comment.start_line),
            px(42.0),
        ));
    }

    blocks
}

/// Renders an NSH 0.8.0 inter-line `EditorBlock` (inline Typst error lens or inline Review Comment card).
fn render_editor_inline_block(
    block: &EditorBlock,
    typst_live: Signal<TypstLiveState>,
    review_comments: Signal<Vec<ReviewComment>>,
    on_studio_action: impl Fn(TypstStudioAction) + Copy + 'static,
) -> AnyElement {
    if let Some(idx_str) = block.id.as_str().strip_prefix("diag:")
        && let Ok(idx) = idx_str.parse::<usize>()
    {
        let diag_text = typst_live
            .with_untracked(|st| st.diagnostic_lines.get(idx).cloned())
            .unwrap_or_default();
        let is_warning = diag_text.starts_with("[Warning]");
        return view()
            .test_id("editor-inline-diag-block")
            .size_full()
            .px(px(10.0))
            .flex_row()
            .items_center()
            .gap_2()
            .bg(move || theme().secondary)
            .border_l_1()
            .border_color(move || {
                if is_warning {
                    theme().primary
                } else {
                    theme().destructive
                }
            })
            .child(icon_view(Icon::AlertTriangle, 12.0))
            .child(
                text(diag_text)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if is_warning {
                            theme().primary
                        } else {
                            theme().destructive
                        }
                    }),
            )
            .into_element();
    }

    if let Some(comment_id) = block.id.as_str().strip_prefix("comment:") {
        let cid_owned = comment_id.to_owned();
        let cid_for_reply = cid_owned.clone();
        let cid_for_resolve = cid_owned.clone();
        let snapshot = review_comments.with_untracked(|list| {
            list.iter()
                .find(|c| c.id == cid_owned)
                .map(|c| (c.author.clone(), c.body.clone(), c.replies.len()))
        });
        let (author, body, reply_count) =
            snapshot.unwrap_or_else(|| ("Author".to_owned(), String::new(), 0));
        let reply_badge = if reply_count == 0 {
            String::new()
        } else {
            format!(
                " · {reply_count} repl{}",
                if reply_count == 1 { "y" } else { "ies" }
            )
        };
        return view()
            .test_id("editor-inline-comment-block")
            .size_full()
            .px(px(10.0))
            .py(px(4.0))
            .flex_row()
            .items_center()
            .gap_2()
            .bg(move || theme().popover)
            .border_l_1()
            .border_color(move || theme().primary)
            .border_b_1()
            .child(pill_badge(format!("Comment · {author}{reply_badge}")))
            .child(
                view().flex_1().overflow_hidden().child(
                    text(body)
                        .text_xs()
                        .text_color(move || theme().popover_foreground),
                ),
            )
            .child(action_button("Reply", ButtonVariant::Ghost, move || {
                on_studio_action(TypstStudioAction::ReplyToComment(cid_for_reply.clone()));
            }))
            .child(action_button(
                "Resolve",
                ButtonVariant::Secondary,
                move || {
                    on_studio_action(TypstStudioAction::ToggleResolveComment {
                        id: cid_for_resolve.clone(),
                        resolved: true,
                    });
                },
            ))
            .into_element();
    }

    view().size_full().into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_nsh_080_interline_blocks_for_typst_diagnostics_and_unresolved_comments() {
        let live = TypstLiveState {
            diagnostic_lines: vec![
                "[Error] L4:2 unknown variable `foo`".to_owned(),
                "[Error] L4:8 second error on same line deduped".to_owned(),
                "[Warning] L9:1 unused label".to_owned(),
                "[Hint] L12:1 hint ignored".to_owned(),
            ],
            ..Default::default()
        };
        let comments = vec![
            ReviewComment {
                id: "c1".to_owned(),
                file_key: "paper.typ".to_owned(),
                start_line: 2,
                start_col: 0,
                end_line: 3,
                end_col: 5,
                quote: "intro".to_owned(),
                author: "Reviewer".to_owned(),
                body: "Clarify theorem assumptions.".to_owned(),
                created_unix_s: 0,
                resolved: false,
                replies: Vec::new(),
            },
            ReviewComment {
                id: "c2".to_owned(),
                file_key: "paper.typ".to_owned(),
                start_line: 5,
                start_col: 0,
                end_line: 5,
                end_col: 4,
                quote: "done".to_owned(),
                author: "Reviewer".to_owned(),
                body: "Already resolved".to_owned(),
                created_unix_s: 0,
                resolved: true,
                replies: Vec::new(),
            },
        ];

        let blocks = build_typst_editor_blocks(&live, "typst", &comments);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].id.as_str(), "diag:0");
        assert_eq!(blocks[0].line, 3); // 0-based line for L4
        assert_eq!(blocks[1].id.as_str(), "diag:2");
        assert_eq!(blocks[1].line, 8); // 0-based line for L9
        assert_eq!(blocks[2].id.as_str(), "comment:c1");
        assert_eq!(blocks[2].line, 3);
    }

    #[test]
    fn exposes_nsh_080_native_typst_snippet_completions_with_tabstop_placeholders() {
        let markup_items = build_typst_editor_completions("eq", None, "eq", 2, &[]);
        let eq = markup_items
            .iter()
            .find(|item| item.kind == Some(EditorCompletionKind::Snippet))
            .expect("expected at least one native NSH 0.8.0 snippet completion for `eq`");
        let body = eq.insert_text.as_deref().unwrap_or("");
        assert!(
            body.contains("$1") || body.contains("${1"),
            "expected LSP snippet placeholder in body: {body}"
        );

        let math_src = "$ @a $";
        let math_items = build_typst_editor_completions("@a", Some("@"), math_src, 4, &[]);
        assert!(
            math_items
                .iter()
                .any(|item| item.kind == Some(EditorCompletionKind::Snippet)),
            "expected math-scoped snippet completions inside `$ ... $`"
        );
    }

    #[test]
    fn builds_lsp_semantic_tokens_and_inlay_hint_decorations() {
        let src = "#let x = rgb(\"#2563eb\")\n#rect(width: 10pt)\n";
        let hints = vec![LspInlayHint {
            line: 0,
            col: 6,
            label: ": color".to_owned(),
            kind: Some(1),
            padding_left: true,
            padding_right: false,
            tooltip: None,
        }];
        let sem = vec![LspSemanticToken {
            line: 1,
            start_col: 1,
            length: 4,
            token_type: 5,
            modifiers: 0,
        }];
        // Caret on line 1 so line 0 inlay hint renders cleanly while line 1 reveals raw text.
        let decs =
            build_typst_editor_decorations(src, "typst", false, "off", &[1], &[], &hints, &sem);
        assert!(
            decs.iter()
                .any(|d| d.token == Some(EditorToken::Title) && d.range.start.line == 1),
            "expected semantic token decoration on line 1"
        );
        assert!(
            decs.iter().any(|d| d
                .label
                .as_deref()
                .is_some_and(|lbl| lbl.contains(": color"))),
            "expected inlay hint decoration on line 0"
        );
        assert!(
            decs.iter()
                .any(|d| d.class.as_deref().is_some_and(|c| c.contains("#2563eb"))),
            "expected clickable color swatch decoration"
        );
    }
}
