#![forbid(unsafe_code)]
//! Ecclesia Editor workbench shell: customizable desktop UI built natively on NSH,
//! wiring all 18 core Rust engines (Text/Rope/PieceTree/MultiBuffer, 597 Pygments lexers,
//! Syntax/Prose analytics, Buffer Notes SQLite WAL+FTS5, Search/Transforms/Hex,
//! 3-Tier Modal FSM, Git/Multi-Forge, Typst/Tinymist Studio, LSP 3.18 / Toolchain Manager,
//! DAP Debugger, Integrated Terminal, Remote Dev, Workspace Trust/Vault, Extensions/Emmet).

pub mod clipboard_img;
mod color_picker_ui;
pub mod color_swatches;
pub mod commands;
pub mod completion_flow;
mod context_menu;
pub mod cursor_motion;
pub mod datetime_insert;
mod diagnostics_ui;
pub mod editor_visuals;
pub mod file_drop;
pub mod find_bar;
mod fuzzy_picker_ui;
pub mod inline_diff;
pub mod local_history;
pub mod markdown;
pub mod markdown_blocks;
pub mod markdown_editing;
pub mod minimap;
pub mod multibuffer_ui;
pub mod panels;
pub mod peek_view;
pub mod preview_tabs;
mod rename;
pub mod services;
pub mod settings;
mod settings_ui;
mod shortcuts;
pub mod smooth_motion;
pub mod split_diff;
pub mod start_page;
pub mod sticky_scroll;
mod tab_context_menu;
pub mod tab_list_dropdown;
pub mod tasks_runner;
pub mod typst_assist;
pub mod typst_hover;
pub mod typst_modals;
pub mod typst_preview;
pub mod typst_studio;
pub mod workbench;
pub mod workspace_dropdown;
mod workspace_replace_ui;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use clipboard_img::{
    DecodedClipboardImage, decode_clipboard_image_data_uri, decode_clipboard_image_data_uri_typed,
    read_clipboard_image_png, save_clipboard_image_to_assets,
};
use color_swatches::{
    ProjectPaletteAction, ProjectPaletteModalState, build_color_swatch_decorations_from_matches,
    extract_universal_colors, find_color_match_at_byte, find_color_match_at_swatch_click,
    project_palette_modal_view, scan_project_palette,
};
use commands::{CommandId, eval_quick_input, filter_commands, parse_go_to_line_query};
use completion_flow::{
    CompletionFlowController, DEFAULT_LSP_BUDGET, DEFAULT_LSP_CACHE_TTL, LspCompletionCache,
    RankedCompletionRow, map_lsp_completion_kind, merge_ranked_and_lsp_items, row_to_editor_item,
};
use context_menu::{
    ContextMenuAction, EditorContextMenuState, SpellQuickFixAction, SpellQuickFixState,
    editor_context_menu_view, format_selection_count_summary, resolve_selected_file_path,
    spell_quick_fix_popover_view, trim_and_dedent_selection, uncomment_block_text,
};
use cursor_motion::{
    CursorMotionStyle, CursorTrailRig, MotionMode, modal_enter_motion,
    trigger_panel_resize_animation,
};
use datetime_insert::{
    DEFAULT_DATETIME_FORMAT, DateTimeModalState, SavedDateTimePreset, TimeZoneMode,
    datetime_modal_view, format_now,
};
use diagnostics_ui::{
    DiagnosticsFilter, DiagnosticsItem, DiagnosticsSeverity, diagnostics_drawer_view,
};
use ecclesia_editor::{
    DocumentMetrics, ensure_pygments_highlighter, export_highlighted,
    register_all_pygments_languages,
};
use ecclesia_ext::{SnippetContext, SnippetSession, expand_snippet};
use ecclesia_git::{
    BlameLineInfo, GitFileBadge, GutterHunk, HunkKind, WorkspaceGitSummary, compute_gutter_hunks,
    file_blame_lines, head_file_content, inspect_workspace_git_summary,
};
use ecclesia_modal::{FlashJumpState, InputProfile, add_surround};
use ecclesia_net::NetworkMode;
use ecclesia_search::{
    BIG_FILE_BYTES_THRESHOLD, Base64Variant, BufferTokenIndex, BytesPerRow, CaseKind,
    CaseSensitivity, CompletionRecencyCache, CompletionSourceKind, DuplicateMode, EmptyMode,
    FileReplacePreview, HashAlgo, LocalCompletionQuery, SearchMode, SearchOptions, SortKind,
    SortOrder, SpellChecker, SpellIssue, StyleSlot, TodoKind, TrimSide, WordBoundary,
    WordSpanAtCursor, WorkspaceFileEntry, WorkspaceReplaceQuery, WorkspaceTokenPool,
    apply_workspace_replace, base64_decode, base64_encode, classify_big_file, collapse_whitespace,
    collect_local_completions, compute_active_indent_scope, compute_focus_paragraph_range,
    compute_hash, compute_text_stats, extract_buffer_word_completions,
    extract_path_context_at_cursor, find_matches, format_hex_dump, format_json, fuzzy_filter_files,
    fuzzy_score_match, html_escape, html_unescape, index_workspace_files, join_lines,
    live_grep_workspace, minify_json, number_lines, preview_workspace_replace,
    read_file_preview_excerpt, remove_duplicate_lines, remove_empty_lines, reverse_lines,
    scan_buffer_todos, scan_workspace_todos, slugify, smart_quotes, smart_title_case, sort_lines,
    split_lines_at_width, straighten_quotes, toggle_bullet_lines, toggle_quote_lines,
    transform_case, trim_whitespace, url_decode, url_encode,
};
use ecclesia_syntax::{analyze_prose, compute_breadcrumbs, extract_outline};
use ecclesia_text::{Rope, decode_bytes};
use ecclesia_typst::{
    DocumentSnapshot, EditPlan, EditPosition, EditRange, ExportOptions, InProcessJump,
    InlineFormatKind, LspCodeAction, LspFoldingRange, LspHoverInfo, LspInlayHint, LspSemanticToken,
    MathConcealConfig, MathConcealMode, MathConcealSpan, MathLimitBase, MathScriptLevel,
    MathSpanStyle, MathSymCategory, OwnedTypstSnippet, PreviewBackgroundTheme, ReviewComment,
    TypstCursorContext, adjust_heading_level, apply_lsp_text_edits,
    build_rich_typst_hover_markdown, complete_typst_prefix, compute_math_conceals,
    cycle_typst_list, detect_package_import_context, detect_typst_context,
    extract_identifier_at_end, extract_snippet_trigger_at_cursor, extract_tidy_doc_comment,
    extract_typst_color_swatches, extract_typst_labels, extract_typst_pdf_text_layers,
    filter_conceals_for_active_lines, find_exact_typst_snippet, format_package_hover_markdown,
    handle_smart_backspace, handle_smart_ctrl_enter, handle_smart_enter, handle_smart_tab,
    inspect_package_spec_at_cursor, lookup_typst_doc, lookup_typst_doc_target,
    match_typst_snippets, renumber_ordered_lists, search_symbols, search_typst_packages,
    sync_typst_universe_index_online, toggle_inline_wrap, wrap_inline_math,
};
use ecclesia_ui::app_icons::{AppIconStyle, apply_os_app_icon, refresh_open_window_icons};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, action_button_with_tooltip, bar_tooltip, close_action_button,
    close_x_button, keycap, pill_badge, right_tooltip, search_input_with_focus, status_pill,
    top_tooltip, vertical_resize_handle,
};
use ecclesia_ui::file_icons::{FileTypeIcon, file_type_icon_view};
use ecclesia_ui::icons::{
    Icon, ToolbarIconStyle, icon_view, icon_view_sized, icon_view_tinted, set_icons_follow_theme,
    set_toolbar_icon_style,
};
use ecclesia_ui::privacy::{
    apply_os_privacy_shield, privacy_shield_toast_message, refresh_open_window_privacy_shield,
};
use ecclesia_ui::rail_icons::{RailIcon, RailIconPack, rail_icon_view_themed};
use ecclesia_ui::theme::{
    DEFAULT_CODE_FONT_STACK, DEFAULT_MATH_FONT_STACK, Density, FAMILIES, ThemeChoice,
    apply as apply_theme, code_font_stack_for,
};
use ecclesia_ui::ui_scale::{
    apply_os_ui_scale, cross_platform_fallback_scale, platform_handles_native_ui_zoom,
};
use editor_visuals::{
    RainbowBracketCache, WordMatchSummary, build_current_line_editor_styles_for_metrics,
    compute_auto_word_highlight_decorations, compute_gutter_line_number_metrics_for_digits,
};
use file_drop::{
    DroppedFileKind, MAX_DROPPED_FILE_BYTES, classify_dropped_file, format_typst_dropped_asset,
    format_url_paste_over_selection, parse_file_uri,
};
use find_bar::{EditorFindBarState, apply_preserve_case, editor_find_bar_view};
use fuzzy_picker_ui::{
    FuzzyPickerEntry, FuzzyPickerState, FuzzyPickerTab, fuzzy_picker_modal_view,
};
use inline_diff::{
    InlineDiffAction, InlineDiffPeekState, build_unified_patch_for_hunk,
    compute_detailed_diff_hunks, find_hunk_at_line, inline_diff_peek_view, revert_hunk_in_text,
};
use local_history::{
    LocalHistoryStore, TimelineAction, TimelineModalState, TimelineSource, build_unified_timeline,
    load_git_file_at_commit, load_git_file_commits, timeline_modal_view,
};
use markdown::{
    MARKDOWN_SAMPLE, MarkdownViewMode, is_markdown_language, markdown_preview_pane,
    toggle_markdown_task,
};
use markdown_blocks::set_markdown_code_block_language;
use markdown_editing::{
    adjust_markdown_heading_level, cycle_markdown_list, format_markdown_url_paste_over_selection,
    handle_markdown_smart_backspace, handle_markdown_smart_ctrl_enter, handle_markdown_smart_enter,
    handle_markdown_smart_tab, insert_horizontal_rule, insert_or_wrap_link,
    renumber_markdown_ordered_lists, set_heading_level, toggle_blockquote, toggle_code_block,
    toggle_display_math, toggle_markdown_inline, toggle_task_checkbox,
};
use minimap::{
    MinimapSnapshot, MinimapViewport, OverviewMark, OverviewMarkKind,
    centered_minimap_scroll_offset_y, minimap_view,
};
use multibuffer_ui::{
    MultibufferAction, MultibufferExcerpt, MultibufferModalState, MultibufferSource,
    extract_excerpt_lines, multibuffer_modal_view, save_dirty_multibuffer_excerpts,
};
use nsh_base::editor::{
    EditorBlock, EditorCodeActionRequest, EditorCompletionItem, EditorCompletionKind,
    EditorCompletionRequest, EditorDecoration, EditorDefinitionRequest, EditorDefinitionTrigger,
    EditorEdit, EditorEvent, EditorFoldRange, EditorGutterMark, EditorGutterPlacement,
    EditorHoverEvent, EditorSearchResult, EditorTextPressEvent, EditorToken,
};
use nsh_base::{
    Editor, EditorApi, EditorCommand, EditorContextMenuEvent, EditorDiagnostic,
    EditorDiagnosticSeverity, EditorPosition, EditorRange, EditorSelection, button, editor, input,
    theme, title_bar,
};
use nsh_core::desktop::{MenuRole, WindowAttributes, WindowKind, WindowPosition};
use nsh_core::element::desktop::{
    MenuItem as DesktopMenuItem, OpenChange, WindowRef, open_window, set_application_menu,
    window as desktop_window,
};
use nsh_core::element::{Style, StyleRefinement};
use nsh_core::keyboard::KeyEvent;
use nsh_core::platform::Appearance;
use nsh_core::prelude::*;
use nsh_core::{AuxClickButton, AuxClickEvent};
use panels::{
    PanelContext, activate_tab_in_context, flush_live_buffer_to_workbench, next_workspace_color,
    side_panel_drawer, sync_active_tab_into_signals,
};
use peek_view::{
    PeekAction, PeekDefinitionState, extract_symbol_at_cursor, peek_definition_view,
    resolve_symbol_definitions,
};
use preview_tabs::{
    PreviewAreaState, PreviewKind, detect_preview_kind, is_markdown_document, is_typst_document,
    preview_tab_bar_view,
};
use services::{NoteSummaryItem, ServiceHandle, ShellServices};
pub use settings::{LastSessionState, SavedSessionTab};
use settings::{UserSettings, expand_tilde_path, is_app_install_directory};
use settings_ui::{
    EditorPreferencesSettings, SETTINGS_FALLBACK_DEFAULT_SIZE, SettingsCategory,
    SettingsModalState, TypstExperienceSettings, settings_modal_fallback_view,
    settings_window_body_view,
};
use smooth_motion::{
    DEFAULT_EDITOR_FONT_PT, MAX_EDITOR_FONT_PT, MIN_EDITOR_FONT_PT, SmoothScrollState,
    compute_anchored_scroll_y, wheel_delta_to_zoom_notches,
};
use split_diff::{
    SplitDiffAction, SplitDiffModalState, SplitDiffSource, compute_split_diff,
    split_diff_modal_view,
};
use start_page::start_page_view;
use sticky_scroll::{StickyScopeIndex, sticky_scroll_bar_view};
use tab_list_dropdown::{
    TITLEBAR_DROPDOWN_LEFT_SPACER_PX, compute_tab_scroll_into_view_x, compute_tab_strip_overflow,
    compute_tab_strip_step_target, duplicate_tab_ids_to_close, tab_list_dropdown_overlay,
    tab_list_trigger_button,
};
use tasks_runner::{
    TasksModalAction, TasksModalState, WorkspaceTask, discover_workspace_tasks, tasks_modal_view,
};
use typst_assist::{TypstAssistAcceptance, TypstAssistState, typst_assist_popup};
use typst_hover::{TypstHoverAction, TypstHoverState, schedule_hover_dismiss, typst_hover_widget};
use typst_modals::{
    AssetPreviewInfo, CodeActionsState, ColorPickerState, CommentComposerState, ExportModalState,
    MatrixModalState, ReferenceItem, ReferencesPopoverState, RenameSymbolState, SignatureHelpState,
    asset_preview_pane, code_actions_popover, color_picker_popover_view, export_modal_view,
    is_previewable_asset_path, matrix_modal_view, references_popover_view,
    rename_symbol_modal_view, review_comment_composer_modal, signature_help_tooltip_view,
};
use typst_preview::{
    PREVIEW_BAND_THRESHOLD_SCALE, PresentationState, PreviewJumpFlash, PreviewLayoutSplit,
    PreviewRasterRequest, PreviewSearchState, PreviewSelectionState, TypstLiveState,
    TypstPreviewSignals, compute_fit_page_zoom, compute_fit_width_zoom, compute_page_scroll_y_f32,
    effective_preview_dpr, exact_preview_pixel_per_pt, prebuild_themed_band, prebuild_themed_pages,
    preview_base_scale_for, typst_bottom_status_strip, typst_live_preview_pane,
    typst_popout_window_view, typst_presentation_overlay, typst_speaker_window_view,
    typst_top_toolbar_controls, visible_page_bands_pt, visible_page_window_f32,
};
use typst_studio::{TypstExportAction, TypstStudioAction, TypstStudioContext, TypstStudioTab};
use workbench::{
    PanelBehavior, SidePanel, StackDisplayMode, TabId, TabKind, TabVisualStyle, TileLayout,
    WorkbenchState, WorkspaceId,
};
use workspace_dropdown::{
    WorkspaceDialogState, workspace_dialogs_overlay, workspace_switcher_button,
};
use workspace_replace_ui::{
    WorkspaceReplaceFileEntry, WorkspaceReplaceLineDiff, WorkspaceReplaceState,
    workspace_replace_modal_view,
};

/// Controls whether session persistence keeps tabs from other folders or filters to the new workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionSaveScope {
    /// Normal edit, tab open/close/rename, or UI toggle inside the active workspace.
    SameWorkspace,
    /// User explicitly switched workspace roots; drop unrelated project files while keeping
    /// scratch files in the Scratch / Home directory and global Buffer Notes.
    WorkspaceSwitched,
}

const RUST_SAMPLE: &str = r#"//! Ecclesia Editor: Blazingly Fast Native Rust + NSH Editor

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

/// Latest in-memory session snapshot kept synchronized with the live workbench so closing the
/// window (`Alt+F4` / titlebar `×`) always flushes the exact final state before process exit.
static LATEST_SESSION_SNAPSHOT: std::sync::Mutex<Option<(PathBuf, LastSessionState)>> =
    std::sync::Mutex::new(None);

/// Synchronously flushes the latest captured workbench state to `last_session.json` right before
/// the application window closes.
pub fn flush_last_session_before_close() {
    let snapshot = LATEST_SESSION_SNAPSHOT.lock().ok().and_then(|g| g.clone());
    if let Some((path, state)) = snapshot {
        let _ = state.save_to_path(&path);
    }
}

fn update_close_flush_snapshot(path: Option<&PathBuf>, state: &LastSessionState) {
    if let Ok(mut guard) = LATEST_SESSION_SNAPSHOT.lock() {
        *guard = path.map(|p| (p.clone(), state.clone()));
    }
}

/// Per-tab editor viewport scroll top and folded ranges restored atomically before the first
/// painted frame when returning to an open tab.
#[derive(Debug, Clone, Default)]
struct TabEditorViewState {
    top_line: u32,
    folds: Vec<EditorFoldRange>,
}

/// Resolves an image file extension for an OS-pasted [`nsh_core::PastedFile`] from its MIME type
/// or filename.
fn pasted_image_extension(mime: &str, name: &str) -> Option<&'static str> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/svg+xml" => Some("svg"),
        "image/bmp" => Some("bmp"),
        other if other.starts_with("image/") => Some("png"),
        _ => {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".png") {
                Some("png")
            } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
                Some("jpg")
            } else if lower.ends_with(".webp") {
                Some("webp")
            } else if lower.ends_with(".gif") {
                Some("gif")
            } else if lower.ends_with(".svg") {
                Some("svg")
            } else {
                None
            }
        }
    }
}

fn side_panel_to_key(panel: Option<SidePanel>) -> String {
    match panel {
        None => "closed".to_owned(),
        Some(SidePanel::Explorer) => "explorer".to_owned(),
        Some(SidePanel::Workspaces) => "workspaces".to_owned(),
        Some(SidePanel::BufferNotes) => "buffer_notes".to_owned(),
        Some(SidePanel::Search) => "search".to_owned(),
        Some(SidePanel::SourceControl) => "source_control".to_owned(),
        Some(SidePanel::TypstStudio) => "typst_studio".to_owned(),
        Some(SidePanel::Outline) => "outline".to_owned(),
        Some(SidePanel::Diagnostics) => "diagnostics".to_owned(),
        Some(SidePanel::Sessions) => "sessions".to_owned(),
        Some(SidePanel::Terminal) => "terminal".to_owned(),
    }
}

fn side_panel_from_key(key: &str) -> Option<Option<SidePanel>> {
    match key.trim().to_ascii_lowercase().as_str() {
        "closed" | "none" => Some(None),
        "explorer" => Some(Some(SidePanel::Explorer)),
        "workspaces" => Some(Some(SidePanel::Workspaces)),
        "buffer_notes" | "notes" => Some(Some(SidePanel::BufferNotes)),
        "search" => Some(Some(SidePanel::Search)),
        "source_control" | "git" => Some(Some(SidePanel::SourceControl)),
        "typst_studio" => Some(Some(SidePanel::TypstStudio)),
        "outline" => Some(Some(SidePanel::Outline)),
        "diagnostics" => Some(Some(SidePanel::Diagnostics)),
        "sessions" => Some(Some(SidePanel::Sessions)),
        "terminal" => Some(Some(SidePanel::Terminal)),
        _ => None,
    }
}

fn md_mode_to_key(mode: MarkdownViewMode) -> String {
    match mode {
        MarkdownViewMode::Split => "split".to_owned(),
        MarkdownViewMode::PreviewOnly => "preview".to_owned(),
        MarkdownViewMode::SourceOnly => "source".to_owned(),
    }
}

fn md_mode_from_key(key: &str) -> Option<MarkdownViewMode> {
    match key.trim().to_ascii_lowercase().as_str() {
        "split" => Some(MarkdownViewMode::Split),
        "preview" => Some(MarkdownViewMode::PreviewOnly),
        "source" => Some(MarkdownViewMode::SourceOnly),
        _ => None,
    }
}

/// Startup configuration passed from `ecclesia-app` / `ecclesia-cli` into the shell.
#[derive(Debug, Clone, Default)]
pub struct ShellLaunchConfig {
    /// Initial workspace root directory (defaults to remembered workspace or current directory).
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
    /// Enable reading and writing the OS-global last-session file (`last_session.json`).
    /// Defaults to `false` so automated tests stay hermetic; enabled by the desktop binary.
    pub use_global_session: bool,
    /// Optional explicit path for `last_session.json` (used by tests and portable profiles).
    pub session_state_path: Option<PathBuf>,
}

/// Renders the complete frameless NSH shell with default launch config.
pub fn root_shell() -> impl IntoElement {
    root_shell_with_config(ShellLaunchConfig::default())
}

/// Renders the complete frameless NSH shell with explicit startup options.
pub fn root_shell_with_config(config: ShellLaunchConfig) -> impl IntoElement {
    register_all_pygments_languages();
    shortcuts::register_typst_editor_language();

    let session_file = config.session_state_path.clone().or_else(|| {
        config
            .use_global_session
            .then(LastSessionState::default_file_path)
            .flatten()
    });
    let initial_session = session_file
        .as_deref()
        .map(LastSessionState::load_from_path)
        .unwrap_or_default();
    let resumed_workspace = if config.workspace_root.is_none() {
        initial_session.resolved_workspace_root()
    } else {
        None
    };
    let should_restore_full_state = initial_session.remember_last_session
        && config.initial_files.is_empty()
        && !config.start_in_note
        && !config.start_hex;
    let resumed_open_tabs = if should_restore_full_state {
        initial_session.resolved_open_tabs()
    } else {
        Vec::new()
    };
    let resumed_note_id = if should_restore_full_state {
        initial_session.resolved_note_id()
    } else {
        None
    };
    let resumed_document = if should_restore_full_state {
        initial_session.resolved_document_path().or_else(|| {
            if resumed_note_id.is_some() {
                None
            } else {
                resumed_open_tabs
                    .iter()
                    .rev()
                    .find(|t| !t.is_buffer_note())
                    .map(|t| t.path.clone())
            }
        })
    } else {
        None
    };
    let resumed_cursor = (
        initial_session.last_cursor_line,
        initial_session.last_cursor_col,
    );
    let has_explicit_cli_target =
        config.workspace_root.is_some() || !config.initial_files.is_empty();

    let workspace_root = config
        .workspace_root
        .clone()
        .or_else(|| resumed_workspace.clone())
        .unwrap_or_else(|| {
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            if config.use_global_session || is_app_install_directory(&cwd) {
                let dir = UserSettings::load_global().resolved_scratch_home_dir();
                let _ = std::fs::create_dir_all(&dir);
                dir
            } else {
                cwd
            }
        });

    let services = ServiceHandle::new(ShellServices::initialize_with_global_settings(
        workspace_root,
        config.start_offline,
        config.use_global_session,
    ));

    let initial_remember_session = if session_file.is_some() {
        services.with_mut(|mut s| {
            s.user_settings.remember_last_session = initial_session.remember_last_session;
        });
        initial_session.remember_last_session
    } else {
        services.with(|s| s.user_settings.remember_last_session)
    };
    let remember_last_session = signal(initial_remember_session);
    let session_file_sig = signal(session_file);
    let last_session_state = signal(initial_session.clone());
    let session_summary = signal(initial_session.summary_label());
    let session_cursor_save_seq = signal(0_u64);

    let initial_wb = WorkbenchState::starter(RUST_SAMPLE, TYPST_SAMPLE, PYTHON_SAMPLE);
    let initial_active_id = initial_wb.active_tab().map(|t| t.id);
    let wb = signal(initial_wb);
    let active_tab_id = signal(initial_active_id);
    let editor_ref = component_ref::<Editor>();
    let tab_view_states = stored(HashMap::<workbench::TabId, TabEditorViewState>::new());

    let offline_mode = signal(config.start_offline);
    let workspace_trusted = signal(services.with(|s| s.is_workspace_trusted()));
    let restored_panel = if should_restore_full_state {
        initial_session
            .sidebar_panel
            .as_deref()
            .and_then(side_panel_from_key)
            .unwrap_or(Some(SidePanel::Explorer))
    } else {
        Some(SidePanel::Explorer)
    };
    let active_panel = signal(restored_panel);
    let last_active_panel = signal(restored_panel.unwrap_or(SidePanel::Explorer));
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
    let initial_app_icon = services.with(|s| s.user_settings.parsed_app_icon_style());
    let initial_rail_pack = services.with(|s| s.user_settings.parsed_rail_icon_pack());
    let initial_toolbar_icon_style = services.with(|s| s.user_settings.parsed_toolbar_icon_style());
    let initial_sync_icons = services.with(|s| s.user_settings.sync_icons_with_theme);
    let initial_prevent_screen_capture = services.with(|s| s.user_settings.prevent_screen_capture);
    set_toolbar_icon_style(initial_toolbar_icon_style);
    set_icons_follow_theme(initial_sync_icons);
    if services.with(|s| s.use_global_settings) {
        apply_os_app_icon(initial_app_icon, false);
        let _ = apply_os_privacy_shield(initial_prevent_screen_capture);
    }
    let app_icon_style = signal(initial_app_icon);
    let prevent_screen_capture = signal(initial_prevent_screen_capture);
    if services.with(|s| s.use_global_settings) {
        effect(move || {
            let current = app_icon_style.get();
            apply_os_app_icon(current, false);
        });
    }
    let rail_icon_pack = signal(initial_rail_pack);
    let toolbar_icon_style = signal(initial_toolbar_icon_style);
    let sync_icons_with_theme = signal(initial_sync_icons);
    let quick_open = signal(false);
    let quick_query = signal(String::new());
    let go_to_line_open = signal(false);
    let go_to_line_query = signal(String::new());
    let context_menu = signal(EditorContextMenuState::default());
    let begin_select_anchor = signal(Option::<EditorPosition>::None);
    let word_wrap = signal(services.with(|s| s.user_settings.word_wrap));
    let spell_check_enabled = signal(services.with(|s| s.user_settings.spell_check_enabled));
    let show_whitespaces = signal(services.with(|s| s.user_settings.show_whitespaces));
    let show_line_numbers = signal(services.with(|s| s.user_settings.show_line_numbers));
    let scroll_beyond_last_line =
        signal(services.with(|s| s.user_settings.scroll_beyond_last_line));
    let scroll_beyond_last_line_count =
        signal(services.with(|s| s.user_settings.clamped_scroll_beyond_last_line_count()));
    let current_line_style = signal(services.with(|s| s.user_settings.parsed_current_line_style()));
    let tab_list_open = signal(false);
    let spell_rev = signal(0_u64);
    let style_token_rev = signal(0_u64);
    let selected_text_sig = signal(String::new());
    let diag_cursor_idx = signal(0_usize);
    let spell_cursor_idx = signal(0_usize);
    let nav_back = signal(Vec::<workbench::TabId>::new());
    let nav_forward = signal(Vec::<workbench::TabId>::new());
    let ws_popover_open = signal(false);
    let ws_dialog_state = signal(WorkspaceDialogState::Closed);
    let close_ws_dialogs = move || {
        ws_dialog_state.set(WorkspaceDialogState::Closed);
        ws_popover_open.set(false);
    };
    effect(move || {
        let open = ws_dialog_state.get() != WorkspaceDialogState::Closed;
        if ws_popover_open.get_untracked() != open {
            ws_popover_open.set(open);
        }
    });
    let summary_open = signal(false);
    let break_mode = signal(false);
    let home_open = signal(should_restore_full_state && initial_session.start_page_open);
    let terminal_open = signal(should_restore_full_state && initial_session.terminal_open);
    let hex_mode =
        signal(config.start_hex || (should_restore_full_state && initial_session.hex_mode));
    let settings_open = signal(false);
    let settings_fallback_open = signal(false);
    let settings_modal_size = signal(SETTINGS_FALLBACK_DEFAULT_SIZE);
    let detached_settings = stored(None::<WindowRef>);
    let settings_toggle_handler = stored(None::<std::rc::Rc<dyn Fn()>>);
    let settings_category = signal(SettingsCategory::default());
    let settings_search_query = signal(String::new());
    let datetime_modal_open = signal(false);
    let datetime_default_format =
        signal(services.with(|s| s.user_settings.datetime_default_format.clone()));
    let datetime_pattern_input =
        signal(services.with(|s| s.user_settings.datetime_default_format.clone()));
    let datetime_label_input = signal(String::new());
    let datetime_tz_mode = signal(services.with(|s| {
        if s.user_settings.datetime_use_utc {
            TimeZoneMode::Utc
        } else {
            TimeZoneMode::Local
        }
    }));
    let datetime_custom_presets =
        signal(services.with(|s| s.user_settings.datetime_custom_presets.clone()));
    let typst_auto_compile = signal(services.with(|s| s.user_settings.typst_auto_compile));
    let markdown_auto_preview = signal(services.with(|s| s.user_settings.markdown_auto_preview));
    let md_mode = signal(if should_restore_full_state {
        initial_session
            .markdown_view_mode
            .as_deref()
            .and_then(md_mode_from_key)
            .unwrap_or(MarkdownViewMode::Split)
    } else {
        MarkdownViewMode::Split
    });
    let preview_area = signal(PreviewAreaState::default());
    let preview_selection = signal(PreviewSelectionState::default());
    let preview_scroll_ref = element_ref();
    let tab_strip_scroll_ref = element_ref();
    let tab_strip_scroll_x = signal(0.0_f32);
    let tab_strip_viewport_w = signal(0.0_f32);
    let tab_strip_content_w = signal(0.0_f32);
    let tab_strip_layouts: Rc<RefCell<HashMap<workbench::TabId, (f32, f32)>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let suppress_editor_sync = signal(false);
    let text_layer_loading_tabs = signal(HashSet::<u64>::new());
    let editor_focus_rev = signal(0_u64);
    let editor_focused = signal(false);
    let editor_completion_open = signal(false);
    let restored_font_pt = if should_restore_full_state {
        initial_session
            .editor_font_size_x10
            .map(|v| (v as f32 / 10.0).clamp(9.0, 28.0))
            .unwrap_or_else(|| services.with(|s| s.user_settings.clamped_editor_font_size_pt()))
    } else {
        services.with(|s| s.user_settings.clamped_editor_font_size_pt())
    };
    let editor_font_family = signal(services.with(|s| s.user_settings.editor_font_family.clone()));
    let editor_font_size = signal(restored_font_pt);
    let restored_zoom = if should_restore_full_state {
        initial_session
            .preview_zoom_percent
            .map(|z| z.clamp(50, 300))
            .unwrap_or(100)
    } else {
        100
    };
    let restored_fit_width = if should_restore_full_state {
        initial_session.preview_fit_width.unwrap_or(true)
    } else {
        true
    };
    let typst_zoom = signal(restored_zoom);
    let typst_zoom_f32 = signal(restored_zoom as f32);
    let preview_fit_width = signal(restored_fit_width);
    let preview_scroll_y = signal(0.0_f32);
    let preview_tab_scroll_y = signal(HashMap::<workbench::TabId, f32>::new());
    let preview_last_user_scroll_at = signal(None::<std::time::Instant>);
    let default_sidebar_w = Density::Regular.metrics().drawer_default_width;
    let sidebar_width_px = signal(default_sidebar_w);
    let sidebar_drag_start = signal(default_sidebar_w);
    let preview_split_ratio = signal(0.50_f32);
    let split_drag_start = signal(0.50_f32);
    let split_row_width = signal(1000.0_f32);
    let smooth_scrolling = signal(services.with(|s| s.user_settings.typst_smooth_scrolling));
    let cursor_motion_enabled = signal(services.with(|s| s.user_settings.cursor_motion_enabled));
    let cursor_motion_style = signal(services.with(|s| {
        s.user_settings
            .cursor_motion_style
            .parse::<CursorMotionStyle>()
            .unwrap_or_default()
    }));
    let cursor_motion_speed_pct =
        signal(services.with(|s| s.user_settings.clamped_cursor_motion_speed_pct()));
    let cursor_rig = CursorTrailRig::new();
    let smooth_scroll = signal(SmoothScrollState::new());
    let smooth_scroll_pumping = signal(false);
    let editor_target_font_pt = signal(editor_font_size.get_untracked());
    let editor_decoration_font_pt = signal(editor_font_size.get_untracked());
    let editor_zoom_frame_pending = signal(false);
    let editor_zoom_seq = signal(0_u64);
    let typst_icon_size_save_seq = signal(0_u64);
    let session_save_seq = signal(0_u64);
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
    let current_cursor_col = signal(0_u32);
    let active_caret_lines = signal(vec![0_u32]);
    let editor_top_line = signal(0_u32);
    let terminal_rev = signal(0_u64);

    // Persisted toggles + runtime state for editor productivity features:
    let sticky_scroll_enabled = signal(services.with(|s| s.user_settings.sticky_scroll_enabled));
    let auto_highlight_word_enabled =
        signal(services.with(|s| s.user_settings.auto_highlight_word_enabled));
    let rainbow_brackets_enabled =
        signal(services.with(|s| s.user_settings.rainbow_brackets_enabled));
    let minimap_enabled = signal(services.with(|s| s.user_settings.minimap_enabled));
    let color_swatches_enabled = signal(services.with(|s| s.user_settings.color_swatches_enabled));
    let local_history_enabled = signal(services.with(|s| s.user_settings.local_history_enabled));
    let scratch_home_dir = signal(services.with(|s| s.scratch_home_dir.display().to_string()));
    let explorer_hide_binaries = signal(services.with(|s| s.user_settings.explorer_hide_binaries));

    let word_match_summary = signal(WordMatchSummary::default());
    let inline_diff_peek = signal(InlineDiffPeekState::default());
    let split_diff_modal = signal(SplitDiffModalState::default());
    let timeline_modal = signal(TimelineModalState::default());
    let project_palette_modal = signal(ProjectPaletteModalState::default());
    let multibuffer_modal = signal(MultibufferModalState::default());
    let peek_definition_state = signal(PeekDefinitionState::default());
    let tasks_modal = signal(TasksModalState::default());
    let spell_quick_fix = signal(SpellQuickFixState::default());
    let find_bar = signal(EditorFindBarState::default());

    // Track D (pure-Rust completion engine): incremental per-tab token index,
    // session LRU acceptance recency cache, client-side LSP prefix cache, and generation-stamped
    // async flow controller.
    let workspace_token_pool = signal(WorkspaceTokenPool::default());
    let completion_recency = signal(CompletionRecencyCache::default());
    let lsp_completion_cache = signal(LspCompletionCache::default());
    let completion_flow = signal(CompletionFlowController::default());

    let initial_preview_dark = if should_restore_full_state {
        initial_session
            .preview_dark_mode
            .unwrap_or_else(|| services.with(|s| s.user_settings.typst_preview_dark_mode))
    } else {
        services.with(|s| s.user_settings.typst_preview_dark_mode)
    };
    let fallback_bg_theme = if initial_preview_dark {
        PreviewBackgroundTheme::Dark
    } else {
        PreviewBackgroundTheme::Original
    };
    let initial_preview_bg_theme = if should_restore_full_state {
        initial_session
            .preview_bg_theme
            .as_deref()
            .and_then(PreviewBackgroundTheme::parse)
            .unwrap_or_else(|| {
                services.with(|s| {
                    PreviewBackgroundTheme::parse(&s.user_settings.typst_preview_bg_theme)
                        .unwrap_or(fallback_bg_theme)
                })
            })
    } else {
        services.with(|s| {
            PreviewBackgroundTheme::parse(&s.user_settings.typst_preview_bg_theme)
                .unwrap_or(fallback_bg_theme)
        })
    };
    let typst_preview_dark = signal(initial_preview_dark || initial_preview_bg_theme.is_dark());
    let typst_preview_bg_theme = signal(initial_preview_bg_theme);
    let typst_bg_picker_open = signal(false);
    let typst_icon_size_px = signal(services.with(|s| s.user_settings.clamped_typst_icon_size()));
    let tab_icon_size_px = signal(services.with(|s| s.user_settings.clamped_tab_icon_size()));
    let start_page_icon_size_px =
        signal(services.with(|s| s.user_settings.clamped_start_page_icon_size()));
    let start_page_font_size_px =
        signal(services.with(|s| s.user_settings.clamped_start_page_font_size()));
    let ui_zoom_pct = signal(services.with(|s| s.user_settings.clamped_ui_zoom_pct()));
    let ui_font_size_px = signal(services.with(|s| s.user_settings.clamped_ui_font_size_px()));
    apply_os_ui_scale(ui_zoom_pct.get_untracked(), ui_font_size_px.get_untracked());
    let typst_symbol_box_size_px =
        signal(services.with(|s| s.user_settings.clamped_typst_symbol_box_size()));
    let typst_symbol_box_save_seq = signal(0_u64);
    let typst_symbol_show_names =
        signal(services.with(|s| s.user_settings.typst_symbol_show_names));
    let typst_symbol_fill_pct =
        signal(services.with(|s| s.user_settings.clamped_typst_symbol_fill_pct()));
    let typst_symbols_hovered = signal(false);
    let typst_symbols_focused = signal(false);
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
    let inproc_compile_seqs = signal(std::collections::HashMap::<workbench::TabId, u64>::new());
    let inproc_worker_running = signal(false);
    let inproc_pending = signal(HashMap::<workbench::TabId, (String, bool)>::new());
    let inproc_hidpi_kick = signal(Option::<(workbench::TabId, u64)>::None);
    let inproc_hidpi_seq = signal(0_u64);
    let inproc_kick_rev = signal(0_u64);
    let inproc_zoom_pending = signal(Option::<(workbench::TabId, PreviewRasterRequest)>::None);
    let inproc_zoom_running = signal(false);
    let inproc_zoom_kick_rev = signal(0_u64);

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
    let hover_card = signal(TypstHoverState::default());
    let root_viewport_size = signal((1280.0_f32, 800.0_f32));
    let universe_sync_started = signal(false);
    let code_actions_state = signal(CodeActionsState::default());
    let comment_composer = signal(CommentComposerState::default());
    let active_asset_preview = signal(Option::<AssetPreviewInfo>::None);

    let typst_assist = signal(TypstAssistState::default());
    let chord_pending = signal(false);

    let initial_input_profile = services.with(|s| {
        match s
            .user_settings
            .input_profile
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "modal" => InputProfile::Modal,
            "hybrid" => InputProfile::Hybrid,
            _ => InputProfile::Standard,
        }
    });
    let input_profile = signal(initial_input_profile);
    let toast_status = signal(SharedString::from("Ready"));

    let note_search_query = signal(String::new());
    let notes_revision = signal(0_u64);
    let find_query = signal(String::new());
    let typst_sym_query = signal(String::new());
    let commit_msg = signal(String::new());

    let active_lang = signal(SharedString::from("rust"));
    let buffer_text = signal(RUST_SAMPLE.to_owned());
    // Debounced snapshot of `buffer_text` (updated 160 ms after typing pauses or immediately on
    // tab switches / programmatic edits) so heavy document analytics (outline, spell check, git
    // diff hunks, decorations, stats) NEVER stall keystrokes on the UI thread.
    let analysis_text = signal(RUST_SAMPLE.to_owned());
    let analysis_seq = signal(0_u64);
    let analysis_pending_lsp = signal(false);
    let spell_job_seq = signal(0_u64);
    let git_hunk_job_seq = signal(0_u64);
    let rope_state = signal(Rope::from_text(RUST_SAMPLE));
    let metrics = Density::Regular.metrics();

    let mut resumed_preview_tab_ids: Vec<(workbench::TabId, String, PreviewKind)> = Vec::new();
    let mut restored_active_preview = false;
    let restored_html_mode = should_restore_full_state && initial_session.preview_html_mode;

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
    } else if !resumed_open_tabs.is_empty() {
        let mut active_restored_id: Option<workbench::TabId> = None;
        let mut active_restored_title = String::new();
        let mut active_restored_lang = String::from("text");
        let mut active_restored_text = String::new();
        let mut active_restored_cursor = resumed_cursor;

        for saved_tab in &resumed_open_tabs {
            if let Some(note_id) = saved_tab
                .note_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                let Some(note) = services.with(|s| s.get_persistent_note(note_id)) else {
                    continue;
                };
                let lang = if note.language.trim().is_empty() {
                    "markdown".to_owned()
                } else {
                    note.language.clone()
                };
                ensure_pygments_highlighter(&lang);
                let title = note.title.clone();
                let body = note.content.clone();
                let mut opened_id = None;
                wb.update(|w| {
                    w.open_tab(
                        title.clone(),
                        lang.clone(),
                        body.clone(),
                        TabKind::BufferNote {
                            note_id: note.id.clone(),
                            global: saved_tab.note_global || note.scope_label == "Global",
                        },
                        false,
                    );
                    opened_id = w.active_tab().map(|t| t.id);
                });
                if let Some(tid) = opened_id {
                    if saved_tab.preview_open
                        && let Some(kind) = detect_preview_kind(&lang, &title, true)
                    {
                        resumed_preview_tab_ids.push((tid, title.clone(), kind));
                    }
                    let is_saved_active = resumed_note_id.as_deref() == Some(note_id);
                    if is_saved_active || active_restored_id.is_none() {
                        active_restored_id = Some(tid);
                        active_restored_title = title;
                        active_restored_lang = lang;
                        active_restored_text = body;
                        active_restored_cursor = if is_saved_active {
                            resumed_cursor
                        } else {
                            (saved_tab.cursor_line, saved_tab.cursor_col)
                        };
                        restored_active_preview = saved_tab.preview_open;
                    }
                }
                continue;
            }

            let Ok(raw) = std::fs::read(&saved_tab.path) else {
                continue;
            };
            let decoded = decode_bytes(&raw).text;
            let title = saved_tab
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_owned();
            let lang = ecclesia_editor::detect_language(Some(&title), &decoded)
                .unwrap_or("text")
                .to_owned();
            ensure_pygments_highlighter(&lang);
            let is_typst = is_typst_document(&lang, &title);
            let mut opened_id = None;
            wb.update(|w| {
                w.open_tab(
                    title.clone(),
                    lang.clone(),
                    decoded.clone(),
                    TabKind::File {
                        path: Some(saved_tab.path.to_string_lossy().into_owned()),
                    },
                    is_typst,
                );
                opened_id = w.active_tab().map(|t| t.id);
            });
            if let Some(tid) = opened_id {
                if saved_tab.preview_open
                    && let Some(kind) = detect_preview_kind(&lang, &title, false)
                {
                    resumed_preview_tab_ids.push((tid, title.clone(), kind));
                }
                let is_saved_active = resumed_note_id.is_none()
                    && resumed_document.as_deref() == Some(saved_tab.path.as_path());
                if is_saved_active || active_restored_id.is_none() {
                    active_restored_id = Some(tid);
                    active_restored_title = title;
                    active_restored_lang = lang;
                    active_restored_text = decoded;
                    active_restored_cursor = if is_saved_active {
                        resumed_cursor
                    } else {
                        (saved_tab.cursor_line, saved_tab.cursor_col)
                    };
                    restored_active_preview = saved_tab.preview_open;
                }
            }
        }
        if let Some(tid) = active_restored_id {
            wb.update(|w| w.activate_tab(tid));
            active_tab_id.set(Some(tid));
            active_lang.set(SharedString::from(active_restored_lang));
            buffer_text.set(active_restored_text.clone());
            rope_state.set(Rope::from_text(&active_restored_text));
            current_cursor_line.set(active_restored_cursor.0.saturating_add(1));
            current_cursor_col.set(active_restored_cursor.1);
            let ws_label = services.with(|s| s.workspace_folder_name());
            toast_status.set(SharedString::from(format!(
                "Resumed: {active_restored_title} ({ws_label})"
            )));
        }
    } else if resumed_workspace.is_some() {
        let ws_label = services.with(|s| s.workspace_folder_name());
        toast_status.set(SharedString::from(format!("Resumed workspace: {ws_label}")));
    }

    // Synchronize initial `analysis_text` with whichever file or session was loaded at boot.
    analysis_text.set(buffer_text.get_untracked());

    // Whenever the user switches tabs, flush `analysis_text` immediately so outline, spell check,
    // git gutter hunks, and decorations reflect the newly focused document right away.
    effect(move || {
        let _ = active_tab_id.get();
        let current = buffer_text.get_untracked();
        if analysis_text.with_untracked(|cur| cur != &current) {
            untracked(|| analysis_text.set(current));
        }
    });

    // Keep the active open-file tab smoothly scrolled into view inside the horizontal titlebar
    // tab strip whenever tabs are opened or switched (from Explorer, Quick Open, or Tab List).
    let tab_strip_layouts_for_effect = Rc::clone(&tab_strip_layouts);
    effect(move || {
        let active_id = active_tab_id.get();
        let (live_ids, all_open_ids): (HashSet<workbench::TabId>, HashSet<workbench::TabId>) = wb
            .with(|w| {
                let ws_ids = w
                    .workspace_tabs(w.active_workspace)
                    .into_iter()
                    .map(|t| t.id)
                    .collect();
                let all_ids = w.tabs.iter().map(|t| t.id).collect();
                (ws_ids, all_ids)
            });
        tab_strip_layouts_for_effect
            .borrow_mut()
            .retain(|id, _| live_ids.contains(id));
        tab_view_states.with(|map| map.retain(|id, _| all_open_ids.contains(id)));
        let Some(target_id) = active_id else {
            return;
        };
        let layouts = Rc::clone(&tab_strip_layouts_for_effect);
        spawn(async move {
            next_frame().await;
            let Some((tab_left, tab_w)) = layouts.borrow().get(&target_id).copied() else {
                return;
            };
            let sx = tab_strip_scroll_x.get_untracked();
            let vw = tab_strip_viewport_w.get_untracked();
            let cw = tab_strip_content_w.get_untracked();
            if let Some(target_x) = compute_tab_scroll_into_view_x(sx, vw, cw, tab_left, tab_w) {
                tab_strip_scroll_x.set(target_x);
                tab_strip_scroll_ref.scroll_to(
                    nsh_core::geometry::point(px(target_x), px(0.0)),
                    smooth_scrolling.get_untracked(),
                );
            }
        });
    });

    let doc_metrics = computed(move || rope_state.with(|r| DocumentMetrics::from_rope(r, None)));
    let prose_metrics = computed(move || {
        let lang = active_lang.get();
        rope_state.with(|r| analyze_prose(r, lang.as_str(), None))
    });
    let doc_text_stats = computed(move || analysis_text.with(|txt| compute_text_stats(txt)));
    let selection_stats = computed(move || selected_text_sig.with(|sel| compute_text_stats(sel)));
    // Reactive Markdown source for whichever Markdown tab is active in the right-side Preview Area.
    // Guarded on `PreviewKind::Markdown` so typing in Typst/Rust/Python files never triggers
    // Markdown preview or prose recomputation!
    let preview_md_source = computed(move || {
        let md_target_id = preview_area.with(|p| {
            p.active_tab()
                .filter(|t| t.kind == PreviewKind::Markdown)
                .map(|t| t.source_tab_id)
        });
        let Some(target_id) = md_target_id else {
            return String::new();
        };
        if Some(target_id) == active_tab_id.get() {
            buffer_text.get()
        } else {
            wb.with(|w| {
                w.tabs
                    .iter()
                    .find(|t| t.id == target_id)
                    .map_or_else(String::new, |t| t.content.clone())
            })
        }
    });
    let preview_md_prose = computed(move || {
        let md_target_id = preview_area.with(|p| {
            p.active_tab()
                .filter(|t| t.kind == PreviewKind::Markdown)
                .map(|t| t.source_tab_id)
        });
        let Some(target_id) = md_target_id else {
            return ecclesia_syntax::ProseMetrics::default();
        };
        if Some(target_id) == active_tab_id.get() {
            rope_state.with(|r| analyze_prose(r, "markdown", None))
        } else {
            let src = wb.with(|w| {
                w.tabs
                    .iter()
                    .find(|t| t.id == target_id)
                    .map_or_else(String::new, |t| t.content.clone())
            });
            let r = Rope::from_text(&src);
            analyze_prose(&r, "markdown", None)
        }
    });
    // Off-thread spell checker fed by debounced `analysis_text` so typing never runs Levenshtein
    // distance checks synchronously on the UI thread.
    let live_spell_issues = signal(Vec::<SpellIssue>::new());
    // Incremental per-tab token index (`D2`): updated on debounced `analysis_text` & tab switches
    // using FNV-1a hash skip so completion lookups are O(candidates) with zero per-keystroke rescans.
    effect(move || {
        let active_tid = active_tab_id.get();
        let src = analysis_text.get();
        workspace_token_pool.update(|pool| {
            if let Some(tid) = active_tid {
                pool.update_tab(tid.0, &src);
            }
            wb.with_untracked(|w| {
                for tab in &w.tabs {
                    if Some(tab.id) != active_tid && pool.get_tab(tab.id.0).is_none() {
                        pool.update_tab(tab.id.0, &tab.content);
                    }
                }
            });
        });
    });
    effect(move || {
        let _ = spell_rev.get();
        if !spell_check_enabled.get() {
            if !live_spell_issues.with_untracked(Vec::is_empty) {
                live_spell_issues.set(Vec::new());
            }
            return;
        }
        let txt = analysis_text.get();
        let lang = active_lang.get();
        if txt.len() > 250_000 {
            if !live_spell_issues.with_untracked(Vec::is_empty) {
                live_spell_issues.set(Vec::new());
            }
            return;
        }
        let checker = services.with(|s| s.spell_checker.clone());
        let seq = spell_job_seq.get_untracked().wrapping_add(1);
        spell_job_seq.set(seq);
        spawn(async move {
            let issues =
                blocking(move || checker.check_text_for_language(&txt, lang.as_str(), 120))
                    .await
                    .unwrap_or_default();
            if spell_job_seq.get_untracked() == seq {
                live_spell_issues.set(issues);
            }
        });
    });

    let typst_studio_cx = TypstStudioContext {
        buffer_text: analysis_text,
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
        symbol_box_size_px: typst_symbol_box_size_px,
        symbol_show_names: typst_symbol_show_names,
        symbol_fill_pct: typst_symbol_fill_pct,
        symbols_hovered: typst_symbols_hovered,
        symbols_focused: typst_symbols_focused,
        live_state: typst_live,
        project_fonts: typst_project_fonts,
        current_cursor_line,
        bib_entries: typst_bib_entries,
        packages: typst_packages,
        review_comments: active_review_comments,
        snapshots: active_snapshots,
    };

    let git_file_badges = signal(HashMap::<PathBuf, GitFileBadge>::new());
    let git_summary = signal(WorkspaceGitSummary::default());
    let active_head_text = signal(Option::<String>::None);
    let active_git_hunks = signal(Vec::<GutterHunk>::new());
    let active_git_blame = signal(HashMap::<u32, BlameLineInfo>::new());
    let git_blame_enabled = signal(services.with(|s| s.user_settings.git_blame_enabled));

    let fuzzy_picker = signal(FuzzyPickerState::default());
    let fuzzy_picker_query = signal(String::new());
    let workspace_file_index = signal(Vec::<WorkspaceFileEntry>::new());

    let workspace_replace = signal(WorkspaceReplaceState::default());
    let replace_find_pattern = signal(String::new());
    let replace_with_text = signal(String::new());
    let replace_include_globs = signal(String::new());
    let replace_exclude_globs = signal(String::new());

    let diagnostics_open = signal(false);
    let diagnostics_filter = signal(DiagnosticsFilter::All);
    let diagnostics_items = signal(Vec::<DiagnosticsItem>::new());

    let flash_state = signal(FlashJumpState::new());
    let flash_query = signal(String::new());
    let focus_dim_enabled = signal(services.with(|s| s.user_settings.focus_dim_enabled));
    let auto_pairs_enabled = signal(services.with(|s| s.user_settings.auto_pairs_enabled));

    let big_file_status = computed(move || analysis_text.with(|txt| classify_big_file(txt)));
    let buffer_todo_count = computed(move || {
        analysis_text.with(|txt| {
            if txt.len() < BIG_FILE_BYTES_THRESHOLD {
                scan_buffer_todos(txt).len()
            } else {
                0
            }
        })
    });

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
        prevent_screen_capture,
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
        git_file_badges,
        current_cursor_line,
        scratch_home_dir,
        explorer_hide_binaries,
        typst_icon_size_px,
        typst_studio: typst_studio_cx,
    };

    let typst_experience = TypstExperienceSettings {
        smooth_scrolling,
        cursor_motion_enabled,
        cursor_motion_style,
        cursor_motion_speed_pct,
        math_conceal_enabled,
        math_conceal_mode,
        auto_renumber_lists,
        hover_periscope,
        preserve_images_in_dark,
        prose_shortcuts,
        auto_expand_math_snippets,
        typst_symbol_show_names,
        typst_symbol_fill_pct,
        remember_last_session,
        session_summary,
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

    let build_session_snapshot =
        move |scope: SessionSaveScope| -> (LastSessionState, LastSessionState) {
            let remember = remember_last_session.get_untracked();
            let prev = last_session_state.get_untracked();
            let mut next = prev.clone();
            next.remember_last_session = remember;
            if remember {
                let (ws, scratch_dir) =
                    services.with(|s| (s.workspace_root.clone(), s.scratch_home_dir.clone()));
                next.last_workspace_root = Some(ws.clone());
                let cur_line0 = current_cursor_line.get_untracked().saturating_sub(1);
                let cur_col0 = current_cursor_col.get_untracked();
                let active_tid = active_tab_id.get_untracked();

                // Capture ALL open disk files, scratch files, and persistent Buffer Notes in order.
                let mut open_tabs: Vec<SavedSessionTab> = Vec::new();
                let mut active_disk_path: Option<PathBuf> = None;
                let mut active_note_id: Option<String> = None;
                wb.with_untracked(|w| {
                    for tab in &w.tabs {
                        match &tab.kind {
                            TabKind::File { path: Some(p) } => {
                                let pb = PathBuf::from(p);
                                if scope == SessionSaveScope::WorkspaceSwitched
                                    && !pb.starts_with(&ws)
                                    && !pb.starts_with(&scratch_dir)
                                {
                                    continue;
                                }
                                let is_active = Some(tab.id) == active_tid;
                                let (c_line, c_col) = if is_active {
                                    (cur_line0, cur_col0)
                                } else {
                                    prev.open_tabs
                                        .iter()
                                        .find(|st| !st.is_buffer_note() && st.path == pb)
                                        .map_or((0, 0), |st| (st.cursor_line, st.cursor_col))
                                };
                                let preview_open =
                                    preview_area.with_untracked(|pa| pa.has_tab(tab.id));
                                if is_active {
                                    active_disk_path = Some(pb.clone());
                                }
                                open_tabs.push(SavedSessionTab {
                                    path: pb,
                                    note_id: None,
                                    note_global: false,
                                    cursor_line: c_line,
                                    cursor_col: c_col,
                                    preview_open,
                                });
                            }
                            TabKind::BufferNote { note_id, global } => {
                                if scope == SessionSaveScope::WorkspaceSwitched && !*global {
                                    continue;
                                }
                                let is_active = Some(tab.id) == active_tid;
                                let (c_line, c_col) = if is_active {
                                    (cur_line0, cur_col0)
                                } else {
                                    prev.open_tabs
                                        .iter()
                                        .find(|st| st.note_id.as_deref() == Some(note_id.as_str()))
                                        .map_or((0, 0), |st| (st.cursor_line, st.cursor_col))
                                };
                                let preview_open =
                                    preview_area.with_untracked(|pa| pa.has_tab(tab.id));
                                if is_active {
                                    active_note_id = Some(note_id.clone());
                                }
                                open_tabs.push(SavedSessionTab {
                                    path: PathBuf::new(),
                                    note_id: Some(note_id.clone()),
                                    note_global: *global,
                                    cursor_line: c_line,
                                    cursor_col: c_col,
                                    preview_open,
                                });
                            }
                            _ => {}
                        }
                    }
                });

                next.open_tabs = open_tabs;
                if let Some(doc) = active_disk_path {
                    next.last_document_path = Some(doc);
                    next.last_note_id = None;
                    next.last_cursor_line = cur_line0;
                    next.last_cursor_col = cur_col0;
                } else if let Some(nid) = active_note_id {
                    next.last_document_path = None;
                    next.last_note_id = Some(nid);
                    next.last_cursor_line = cur_line0;
                    next.last_cursor_col = cur_col0;
                } else if scope == SessionSaveScope::WorkspaceSwitched {
                    next.last_document_path = None;
                    next.last_note_id = None;
                    next.last_cursor_line = 0;
                    next.last_cursor_col = 0;
                }

                next.sidebar_panel = Some(side_panel_to_key(active_panel.get_untracked()));
                next.preview_zoom_percent = Some(typst_zoom.get_untracked());
                next.preview_fit_width = Some(preview_fit_width.get_untracked());
                next.preview_dark_mode = Some(typst_preview_dark.get_untracked());
                next.preview_bg_theme =
                    Some(typst_preview_bg_theme.get_untracked().id().to_owned());
                next.preview_html_mode = typst_live.with_untracked(|s| s.html_preview_mode);
                next.editor_font_size_x10 =
                    Some((editor_target_font_pt.get_untracked() * 10.0).round() as u32);
                next.markdown_view_mode = Some(md_mode_to_key(md_mode.get_untracked()));
                next.terminal_open = terminal_open.get_untracked();
                next.hex_mode = hex_mode.get_untracked();
                next.start_page_open = home_open.get_untracked();
            }
            (prev, next)
        };

    let persist_session_state = move |scope: SessionSaveScope| {
        let (prev, next) = build_session_snapshot(scope);
        let target_path = session_file_sig.get_untracked();
        update_close_flush_snapshot(target_path.as_ref(), &next);
        let needs_initial_write = target_path.as_ref().is_some_and(|p| !p.exists());
        if next != prev || needs_initial_write {
            last_session_state.set(next.clone());
            session_summary.set(next.summary_label());
            if let Some(path) = target_path {
                let _ = next.save_to_path(&path);
            }
        }
    };

    // Debounced off-thread session saver: updates the in-memory close-flush snapshot immediately
    // so closing the app even 1ms after zooming still persists the exact latest state, while
    // moving actual JSON disk writes off the UI thread after a 250ms quiet window (0 disk I/O
    // stalls during 120 Hz zoom or rapid UI interactions).
    let persist_session_state_debounced = move || {
        let (prev, next) = build_session_snapshot(SessionSaveScope::SameWorkspace);
        let target_path = session_file_sig.get_untracked();
        update_close_flush_snapshot(target_path.as_ref(), &next);
        let needs_initial_write = target_path.as_ref().is_some_and(|p| !p.exists());
        if next != prev || needs_initial_write {
            last_session_state.set(next.clone());
            session_summary.set(next.summary_label());
            if let Some(path) = target_path {
                let seq = session_save_seq.get_untracked().wrapping_add(1);
                session_save_seq.set(seq);
                spawn(async move {
                    timer(Duration::from_millis(250)).await;
                    if session_save_seq.get_untracked() != seq {
                        return;
                    }
                    let snapshot = last_session_state.get_untracked();
                    let _ = blocking(move || {
                        let _ = snapshot.save_to_path(&path);
                    })
                    .await;
                });
            }
        }
    };

    // Automatically persist session state when sidebar actions modify open scratch notes or
    // renamed files in the Explorer / Buffer Notes panels.
    effect(move || {
        let _notes_rev = notes_revision.get();
        let _ws_rev = workspace_root_rev.get();
        untracked(persist_session_state_debounced);
    });

    if has_explicit_cli_target {
        persist_session_state(SessionSaveScope::SameWorkspace);
    }

    let save_typst_experience = move || {
        services.with_mut(|mut s| {
            s.user_settings.typst_smooth_scrolling = smooth_scrolling.get_untracked();
            s.user_settings.cursor_motion_enabled = cursor_motion_enabled.get_untracked();
            s.user_settings.cursor_motion_style =
                cursor_motion_style.get_untracked().as_str().to_owned();
            s.user_settings.cursor_motion_speed_pct =
                cursor_motion_speed_pct.get_untracked().clamp(
                    cursor_motion::CURSOR_SPEED_PCT_MIN,
                    cursor_motion::CURSOR_SPEED_PCT_MAX,
                );
            s.user_settings.typst_math_conceal_enabled = math_conceal_enabled.get_untracked();
            s.user_settings.typst_math_conceal_mode = math_conceal_mode.get_untracked();
            s.user_settings.typst_auto_renumber_lists = auto_renumber_lists.get_untracked();
            s.user_settings.typst_hover_periscope = hover_periscope.get_untracked();
            s.user_settings.typst_preserve_images_in_dark = preserve_images_in_dark.get_untracked();
            s.user_settings.typst_prose_shortcuts = prose_shortcuts.get_untracked();
            s.user_settings.typst_auto_expand_math_snippets =
                auto_expand_math_snippets.get_untracked();
            s.user_settings.typst_symbol_show_names = typst_symbol_show_names.get_untracked();
            s.user_settings.typst_symbol_fill_pct = typst_symbol_fill_pct.get_untracked().clamp(
                settings::TYPST_SYMBOL_FILL_PCT_MIN,
                settings::TYPST_SYMBOL_FILL_PCT_MAX,
            );
            s.user_settings.remember_last_session = remember_last_session.get_untracked();
            s.save_typst_experience_settings();
        });
        persist_session_state(SessionSaveScope::SameWorkspace);
    };

    // Zero-lag reactive update + 300ms debounced off-thread disk persistence for left Typst Studio
    // symbol box sizing so rapid `Ctrl+Wheel` / `Ctrl+=` / `Ctrl+-` steps do zero I/O during zoom.
    let set_typst_symbol_box_size = move |next_px: u16| {
        let clamped = next_px.clamp(
            settings::TYPST_SYMBOL_BOX_SIZE_MIN,
            settings::TYPST_SYMBOL_BOX_SIZE_MAX,
        );
        if typst_symbol_box_size_px.get_untracked() != clamped {
            typst_symbol_box_size_px.set(clamped);
        }
        let next_seq = typst_symbol_box_save_seq.get_untracked().wrapping_add(1);
        typst_symbol_box_save_seq.set(next_seq);
        spawn(async move {
            timer(Duration::from_millis(300)).await;
            if typst_symbol_box_save_seq.get_untracked() != next_seq {
                return;
            }
            let target = typst_symbol_box_size_px.get_untracked();
            let (_, snapshot, ws_root, save_global) =
                services.with_mut(|mut s| s.stage_typst_symbol_box_size(target));
            let _ = blocking(move || {
                let _ = snapshot.save(&ws_root);
                if save_global {
                    let _ = snapshot.save_global();
                }
            })
            .await;
        });
    };

    let toggle_typst_symbol_show_names = move || {
        let next = !typst_symbol_show_names.get_untracked();
        typst_symbol_show_names.set(next);
        services.with_mut(|mut s| {
            let _ = s.save_typst_symbol_show_names(next);
        });
        toast_status.set(SharedString::from(if next {
            "Typst Studio symbols: Names ON"
        } else {
            "Typst Studio symbols: Names OFF (glyph-only)"
        }));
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

    // Zero-lag reactive update + 250ms debounced off-thread disk persistence for toolbar/rail
    // icon sizing so rapid `Ctrl+=` / `Ctrl+-` zoom steps never block the UI thread on disk I/O.
    let set_typst_icon_size_debounced = move |next_px: u16| -> u16 {
        let clamped = next_px.clamp(settings::TYPST_ICON_SIZE_MIN, settings::TYPST_ICON_SIZE_MAX);
        if typst_icon_size_px.get_untracked() != clamped {
            typst_icon_size_px.set(clamped);
        }
        let next_seq = typst_icon_size_save_seq.get_untracked().wrapping_add(1);
        typst_icon_size_save_seq.set(next_seq);
        spawn(async move {
            timer(Duration::from_millis(250)).await;
            if typst_icon_size_save_seq.get_untracked() != next_seq {
                return;
            }
            let target = typst_icon_size_px.get_untracked();
            let (_, snapshot, ws_root, save_global) =
                services.with_mut(|mut s| s.stage_typst_icon_size(target));
            let _ = blocking(move || {
                let _ = snapshot.save(&ws_root);
                if save_global {
                    let _ = snapshot.save_global();
                }
            })
            .await;
        });
        clamped
    };

    // Atomically commits a crisp DirectWrite font size update with exact viewport-center scroll
    // anchoring so the reading line stays visually steady without blurry bitmap scaling.
    let commit_editor_zoom_now = move |final_pt: f32| {
        let clamped_pt = final_pt.clamp(MIN_EDITOR_FONT_PT, MAX_EDITOR_FONT_PT);
        let old_pt = editor_font_size.get_untracked();
        if (clamped_pt - old_pt).abs() >= 0.01 {
            let base_y = editor_ref
                .api::<EditorApi>()
                .map_or(0.0, |api| api.scroll_offset().y.0);
            let vh = editor_viewport_h.get_untracked();
            let anchored_y = compute_anchored_scroll_y(base_y, old_pt, clamped_pt, vh);
            editor_font_size.set(clamped_pt);
            if let Some(api) = editor_ref.api::<EditorApi>() {
                let x = editor_scroll_x.get_untracked();
                let max_y = editor_scroll_max_y.get_untracked().max(anchored_y);
                smooth_scroll.update(|st| {
                    st.record_programmatic_scroll(anchored_y, max_y);
                    st.visual_y = anchored_y;
                    st.target_y = anchored_y;
                    st.animating = false;
                });
                api.set_scroll_offset(nsh_core::geometry::point(px(x), px(anchored_y)));
            }
            cursor_rig.reset();
        }
    };

    // Instant crisp font zoom modeled on standard desktop code editors:
    // - Commits crisp DirectWrite `editor_font_size` synchronously on Frame 0 (zero blurry GPU
    //   bitmap scaling and zero 140 ms settle pop).
    // - Coalesces rapid bursts (high-polling mouse wheels or held key repeat) to at most one
    //   relayout per display frame via `next_frame()`.
    // - Defers non-critical decoration font rescaling (`editor_decoration_font_pt`) by 110 ms so
    //   `.decorations(...)` executes ZERO times during active zoom gestures (eliminating double
    //   `DisplayMap::rebuild()` work per step).
    let apply_editor_zoom_to = move |raw_target_pt: f32| -> f32 {
        let clamped = raw_target_pt.clamp(MIN_EDITOR_FONT_PT, MAX_EDITOR_FONT_PT);
        let target_pt =
            ((clamped * 2.0).round() * 0.5).clamp(MIN_EDITOR_FONT_PT, MAX_EDITOR_FONT_PT);
        if (editor_target_font_pt.get_untracked() - target_pt).abs() >= 0.01 {
            editor_target_font_pt.set(target_pt);
        }

        if !editor_zoom_frame_pending.get_untracked() {
            commit_editor_zoom_now(target_pt);
            editor_zoom_frame_pending.set(true);
            spawn(async move {
                next_frame().await;
                editor_zoom_frame_pending.set(false);
                let latest = editor_target_font_pt.get_untracked();
                if (latest - editor_font_size.get_untracked()).abs() >= 0.01 {
                    commit_editor_zoom_now(latest);
                }
            });
        }

        let seq = editor_zoom_seq.get_untracked().wrapping_add(1);
        editor_zoom_seq.set(seq);
        spawn(async move {
            timer(Duration::from_millis(110)).await;
            if editor_zoom_seq.get_untracked() != seq {
                return;
            }
            let settled_pt = editor_font_size.get_untracked();
            if (editor_decoration_font_pt.get_untracked() - settled_pt).abs() >= 0.01 {
                editor_decoration_font_pt.set(settled_pt);
            }
        });
        target_pt
    };

    let make_preview_signals = move || TypstPreviewSignals {
        live_state: typst_live,
        zoom_percent: typst_zoom,
        zoom_f32: typst_zoom_f32,
        fit_width_active: preview_fit_width,
        preview_scroll_y,
        preview_dark: typst_preview_dark,
        bg_theme: typst_preview_bg_theme,
        bg_picker_open: typst_bg_picker_open,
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
        smooth_scrolling,
        last_user_scroll_at: preview_last_user_scroll_at,
        scroll_ref: preview_scroll_ref,
    };

    let apply_theme_tokens_only = move || {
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
    };
    let apply_current_theme = move || {
        apply_theme_tokens_only();
        let idx = family_idx.get_untracked() % FAMILIES.len();
        let is_dark = dark_mode.get_untracked();
        services.with_mut(|mut s| s.save_theme_preference(FAMILIES[idx].id, is_dark));
    };
    apply_theme_tokens_only();

    // Lazily extracts selectable PDF text layers for `tab_id` off the UI thread (deduplicated per
    // tab so large 147-page documents never spawn repeated cold PDF compiles on every edit).
    let request_text_layers_for_tab = move |tab_id: workbench::TabId| {
        if !wb.with_untracked(|w| w.is_tab_in_active_workspace(tab_id)) {
            return;
        }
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
            if !layers.is_empty()
                && wb.with_untracked(|w| w.is_tab_in_active_workspace(tab_id))
                && preview_area.with_untracked(|p| p.has_tab(tab_id))
            {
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

    // Root-owned single-flight coalescing worker for on-demand lazy page rasterization, exact-1:1
    // HiDPI viewport-band sharpening (up to 432 PPI), and off-screen RGBA buffer eviction.
    // Because it runs in a root `effect` triggered ONLY when `inproc_zoom_running` transitions
    // `false -> true`, child effect re-runs (scroll, Fit-Width, compile updates) can NEVER cancel
    // an in-flight rasterization and leave a page stuck on `"Rendering page N..."`!
    effect(move || {
        let rev = inproc_zoom_kick_rev.get();
        if rev == 0 {
            return;
        }
        spawn(async move {
            loop {
                let mut next_req = None;
                inproc_zoom_pending.update(|slot| {
                    next_req = slot.take();
                });
                let Some((tid, req)) = next_req else {
                    inproc_zoom_running.set(false);
                    break;
                };
                if !wb.with_untracked(|w| w.is_tab_in_active_workspace(tid)) {
                    continue;
                }
                let Some(session) = services.with(|s| s.get_in_process_typst_for_tab(tid.0)) else {
                    continue;
                };
                let base_target_ppi = (req.base_scale * 72.0).round() as u32;
                let exact_bucket = (req.exact_scale * 100.0).round() as u32;
                let use_bands = req.exact_scale > PREVIEW_BAND_THRESHOLD_SCALE;
                let keep_lo = req.lo.saturating_sub(1);
                let keep_hi = req.hi.saturating_add(1);

                let (pages_to_render, bands_to_render, clear_stale_bands, has_offscreen_rgba) =
                    preview_area.with_untracked(|p| {
                        let entry = p.typst_state_for(tid);
                        if entry.pages.is_empty() {
                            return (
                                Vec::<usize>::new(),
                                Vec::<(usize, f32, f32)>::new(),
                                false,
                                false,
                            );
                        }
                        let end = req.hi.min(entry.pages.len().saturating_sub(1));
                        let pages_needed: Vec<usize> = (req.lo..=end)
                            .filter(|&idx| {
                                entry.pages.get(idx).is_some_and(|pg| {
                                    !pg.is_rendered()
                                        || (pg.width_px as f32 / pg.width_pt().max(1.0) * 72.0
                                            - base_target_ppi as f32)
                                            .abs()
                                            > 16.0
                                })
                            })
                            .collect();
                        let bands_needed: Vec<(usize, f32, f32)> = if use_bands {
                            req.bands
                                .iter()
                                .copied()
                                .filter(|&(pg_idx, y0, y1)| {
                                    entry.pages.get(pg_idx).is_some_and(|pg| {
                                        !pg.crisp_band.as_ref().is_some_and(|b| {
                                            b.render_rev == pg.render_rev
                                                && b.covers(y0, y1, exact_bucket)
                                        })
                                    })
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let clear_bands =
                            !use_bands && entry.pages.iter().any(|pg| pg.crisp_band.is_some());
                        let offscreen = entry.pages.iter().enumerate().any(|(idx, pg)| {
                            (idx < keep_lo || idx > keep_hi)
                                && (pg.rgba_buffer.is_some()
                                    || pg.themed_rgba_buffer.is_some()
                                    || pg.crisp_band.is_some())
                        });
                        (pages_needed, bands_needed, clear_bands, offscreen)
                    });

                if pages_to_render.is_empty()
                    && bands_to_render.is_empty()
                    && !clear_stale_bands
                    && !has_offscreen_rgba
                {
                    continue;
                }

                let bg_theme_now = typst_preview_bg_theme.get_untracked();
                let dark_now = typst_preview_dark.get_untracked();
                let keep_img_now = preserve_images_in_dark.get_untracked();
                let base_scale = req.base_scale;
                let exact_scale = req.exact_scale;

                let (updated_pages, updated_bands) = if pages_to_render.is_empty()
                    && bands_to_render.is_empty()
                {
                    (Vec::new(), Vec::new())
                } else {
                    blocking(move || {
                        let mut out_pages = if pages_to_render.is_empty() {
                            Vec::new()
                        } else {
                            let mut rendered =
                                session.render_pages_at_scale(&pages_to_render, base_scale, false);
                            if !rendered.is_empty() {
                                prebuild_themed_pages(
                                    &mut rendered,
                                    bg_theme_now,
                                    dark_now,
                                    keep_img_now,
                                );
                            }
                            rendered
                        };
                        let mut out_bands = Vec::with_capacity(bands_to_render.len());
                        for (pg_idx, y0_pt, y1_pt) in bands_to_render {
                            if let Some(mut band) =
                                session.render_page_band(pg_idx, y0_pt, y1_pt, exact_scale, false)
                            {
                                prebuild_themed_band(
                                    &mut band,
                                    bg_theme_now,
                                    dark_now,
                                    keep_img_now,
                                );
                                out_bands.push(band);
                            }
                        }
                        // Ensure base pages stay deterministic if empty.
                        let _ = &mut out_pages;
                        (out_pages, out_bands)
                    })
                    .await
                    .unwrap_or_default()
                };

                if !wb.with_untracked(|w| w.is_tab_in_active_workspace(tid)) {
                    continue;
                }

                let apply_to_pages = |pages: &mut [ecclesia_typst::RenderedTypstPage]| {
                    for up in &updated_pages {
                        if let Some(slot) = pages.get_mut(up.page_index)
                            && (!slot.is_rendered() || up.render_rev >= slot.render_rev)
                        {
                            let preserved_band = if use_bands {
                                slot.crisp_band
                                    .take()
                                    .filter(|b| b.render_rev == up.render_rev)
                            } else {
                                None
                            };
                            *slot = up.clone();
                            slot.crisp_band = preserved_band;
                        }
                    }
                    if clear_stale_bands {
                        for slot in pages.iter_mut() {
                            slot.crisp_band = None;
                        }
                    } else if use_bands {
                        for (idx, slot) in pages.iter_mut().enumerate() {
                            if !req.bands.iter().any(|(bi, _, _)| *bi == idx) {
                                slot.crisp_band = None;
                            }
                        }
                    }
                    for band in &updated_bands {
                        if let Some(slot) = pages.get_mut(band.page_index)
                            && band.render_rev >= slot.render_rev
                        {
                            slot.crisp_band = Some(band.clone());
                        }
                    }
                    if has_offscreen_rgba {
                        for (idx, slot) in pages.iter_mut().enumerate() {
                            if idx < keep_lo || idx > keep_hi {
                                slot.evict_rgba_buffers();
                            }
                        }
                    }
                };

                preview_area.update(|p| {
                    if let Some(entry) = p.typst_states.get_mut(&tid) {
                        apply_to_pages(&mut entry.pages);
                    }
                });
                if preview_area.with_untracked(|p| p.active_source_id == Some(tid)) {
                    typst_live.update(|st| {
                        apply_to_pages(&mut st.pages);
                    });
                }
            }
        });
    });

    // O(1) non-spawning enqueue handle for lazy off-screen page rendering, exact-1:1 HiDPI band
    // sharpening, and off-screen RGBA eviction.
    let on_zoom_settled_preview = move |req: PreviewRasterRequest| {
        let target_tab = preview_area
            .with_untracked(|p| p.active_source_id)
            .or_else(|| active_tab_id.get_untracked());
        let Some(tid) = target_tab else {
            return;
        };
        inproc_zoom_pending.set(Some((tid, req)));
        if !inproc_zoom_running.get_untracked() {
            inproc_zoom_running.set(true);
            inproc_zoom_kick_rev.update(|r| *r = r.wrapping_add(1));
        }
    };

    let build_raster_req_for_tab = move |tab_id: workbench::TabId| -> PreviewRasterRequest {
        let z = typst_zoom_f32.get_untracked();
        let sm = typst_slide_mode.get_untracked();
        let dpr = effective_preview_dpr();
        let sy = preview_scroll_y.get_untracked();
        let (_, vh) = preview_viewport_size.get_untracked();
        preview_area.with_untracked(|p| {
            let entry = p.typst_state_for(tab_id);
            let (lo, hi) = visible_page_window_f32(&entry.pages, sy, vh, z, sm);
            let w_pt = entry
                .pages
                .get(lo)
                .or_else(|| entry.pages.first())
                .map_or(595.28, ecclesia_typst::RenderedTypstPage::width_pt);
            let exact_scale = exact_preview_pixel_per_pt(z, w_pt, sm, dpr);
            let base_scale = preview_base_scale_for(exact_scale);
            let bands = if exact_scale > PREVIEW_BAND_THRESHOLD_SCALE {
                visible_page_bands_pt(&entry.pages, sy, vh, z, sm)
            } else {
                Vec::new()
            };
            PreviewRasterRequest {
                lo,
                hi,
                base_scale,
                exact_scale,
                bands,
            }
        })
    };

    // Root-owned debounced idle HiDPI sharpen pass (200 ms after live typing settles):
    // re-rasterizes the active visible pages & exact-1:1 HiDPI viewport band straight from the
    // cached `PagedDocument` with zero Typst recompilation. Because it lives in its own root
    // `effect`, any newer edit automatically supersedes an older timer cleanly.
    effect(move || {
        let Some((tab_id, expected_seq)) = inproc_hidpi_kick.get() else {
            return;
        };
        spawn(async move {
            timer(Duration::from_millis(200)).await;
            if inproc_hidpi_seq.get_untracked() != expected_seq
                || inproc_worker_running.get_untracked()
            {
                return;
            }
            if wb.with_untracked(|w| w.is_tab_in_active_workspace(tab_id))
                && preview_area.with_untracked(|p| p.active_source_id == Some(tab_id))
            {
                on_zoom_settled_preview(build_raster_req_for_tab(tab_id));
            }
        });
    });

    // Root-owned single-flight worker dispatcher for in-process Typst compiles.
    // `inproc_kick_rev` ONLY increments when `inproc_worker_running` transitions `false -> true`,
    // so the root `effect` NEVER cancels an in-flight compile and closing any popover/modal/button
    // can NEVER wedge `inproc_worker_running`.
    effect(move || {
        let rev = inproc_kick_rev.get();
        if rev == 0 {
            return;
        }
        spawn(async move {
            loop {
                // Prefer the currently active preview tab if multiple tabs queued an edit.
                let preferred_tab = preview_area.with_untracked(|p| p.active_source_id);
                let mut next_job: Option<(workbench::TabId, String, bool)> = None;
                inproc_pending.update(|map| {
                    let chosen_tid = preferred_tab
                        .filter(|tid| map.contains_key(tid))
                        .or_else(|| map.keys().next().copied());
                    if let Some(tid) = chosen_tid
                        && let Some((src, fast)) = map.remove(&tid)
                    {
                        next_job = Some((tid, src, fast));
                    }
                });
                let Some((tab_id, cur_source, cur_fast)) = next_job else {
                    inproc_worker_running.set(false);
                    break;
                };
                // Strict zero-activity guard: never compile a tab belonging to a hibernated workspace.
                if !wb.with_untracked(|w| w.is_tab_in_active_workspace(tab_id)) {
                    continue;
                }

                let (file_path, file_dir): (Option<PathBuf>, Option<PathBuf>) =
                    wb.with_untracked(|w| {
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

                let (session, ws_root) = services.with_mut(|mut s| {
                    let sess = s.in_process_typst_for_tab(tab_id.0);
                    // Prefer workspace_root when `file_path` lives inside it so `#import "../..."`
                    // and `/assets/...` project-rooted paths resolve cleanly.
                    let root = match &file_path {
                        Some(fp) if fp.starts_with(&s.workspace_root) => s.workspace_root.clone(),
                        _ => file_dir.clone().unwrap_or_else(|| s.workspace_root.clone()),
                    };
                    (sess, root)
                });
                let entry_path = file_path.unwrap_or_else(|| ws_root.join("paper.typ"));

                inproc_compile_seqs.update(|map| {
                    let slot = map.entry(tab_id).or_insert(0);
                    *slot = slot.wrapping_add(1);
                });

                let zoom_now = typst_zoom_f32.get_untracked();
                let slide_now = typst_slide_mode.get_untracked();
                let dpr_now = effective_preview_dpr();
                let scroll_y_now = preview_scroll_y.get_untracked();
                let (_, vh_now) = preview_viewport_size.get_untracked();
                let existing_w_pt = preview_area.with_untracked(|p| {
                    p.typst_state_for(tab_id)
                        .pages
                        .first()
                        .map_or(595.28, ecclesia_typst::RenderedTypstPage::width_pt)
                });
                let exact_scale =
                    exact_preview_pixel_per_pt(zoom_now, existing_w_pt, slide_now, dpr_now);
                let base_scale = preview_base_scale_for(exact_scale);
                let compile_scale = if cur_fast {
                    base_scale.min(1.35)
                } else {
                    base_scale
                };
                let priority_page = preview_current_page.get_untracked();
                let html_mode_now = preview_area
                    .with_untracked(|p| p.typst_state_for(tab_id).html_preview_mode)
                    || typst_live.with_untracked(|s| s.html_preview_mode);
                let bg_theme_now = typst_preview_bg_theme.get_untracked();
                let dark_now = typst_preview_dark.get_untracked();
                let keep_img_now = preserve_images_in_dark.get_untracked();

                let sess_clone = Arc::clone(&session);
                let root_clone = ws_root.clone();
                let entry_clone = entry_path.clone();
                let src_clone = cur_source;
                let fast_flag = cur_fast;
                let outcome = blocking(move || {
                    // Always rasterize at most 2 lightweight base pages around the visible viewport
                    // in RAM, and on non-fast compiles at high zoom/HiDPI immediately attach the
                    // exact-1:1 physical-pixel viewport band (up to 432 PPI) so the first frame is
                    // native-PDF sharp with minimal RAM & CPU!
                    let mut paged = sess_clone.compile_paged_with_options(
                        &root_clone,
                        &entry_clone,
                        &src_clone,
                        compile_scale,
                        false,
                        priority_page,
                        2,
                    );
                    if paged.succeeded && !paged.pages.is_empty() {
                        if !fast_flag {
                            let bands = visible_page_bands_pt(
                                &paged.pages,
                                scroll_y_now,
                                vh_now,
                                zoom_now,
                                slide_now,
                            );
                            for (pg_idx, y0_pt, y1_pt) in bands {
                                let Some(pg) = paged.pages.get(pg_idx) else {
                                    continue;
                                };
                                let real_exact = exact_preview_pixel_per_pt(
                                    zoom_now,
                                    pg.width_pt(),
                                    slide_now,
                                    dpr_now,
                                );
                                if real_exact > PREVIEW_BAND_THRESHOLD_SCALE
                                    && let Some(band) = sess_clone
                                        .render_page_band(pg_idx, y0_pt, y1_pt, real_exact, false)
                                    && let Some(slot) = paged.pages.get_mut(pg_idx)
                                {
                                    slot.crisp_band = Some(band);
                                }
                            }
                        }
                        prebuild_themed_pages(
                            &mut paged.pages,
                            bg_theme_now,
                            dark_now,
                            keep_img_now,
                        );
                    }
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

                // Discard stale compile results if the tab's workspace hibernated while compiling.
                if !wb.with_untracked(|w| w.is_tab_in_active_workspace(tab_id)) {
                    continue;
                }

                let last_ok_count = if let Ok((res, html_opt)) = outcome {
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
                    if ok { count } else { 0 }
                } else {
                    preview_area.update(|p| {
                        let entry = p.typst_states.entry(tab_id).or_default();
                        entry.compiling = false;
                        if entry.pages.is_empty() && entry.error_text.is_none() {
                            entry.error_text =
                                Some("Typst compilation worker interrupted".to_owned());
                        }
                    });
                    if preview_area.with_untracked(|p| p.active_source_id == Some(tab_id)) {
                        typst_live.update(|st| {
                            st.compiling = false;
                            if st.pages.is_empty() && st.error_text.is_none() {
                                st.error_text =
                                    Some("Typst compilation worker interrupted".to_owned());
                            }
                        });
                    }
                    0
                };

                // Schedule idle HiDPI sharpen pass (base page + exact-1:1 viewport band) when the
                // compile queue settles after a fast live-typing pass.
                if cur_fast
                    && last_ok_count > 0
                    && (exact_scale > 1.40 || exact_scale > PREVIEW_BAND_THRESHOLD_SCALE)
                    && inproc_pending.with_untracked(HashMap::is_empty)
                {
                    let seq = inproc_hidpi_seq.get_untracked().wrapping_add(1);
                    inproc_hidpi_seq.set(seq);
                    inproc_hidpi_kick.set(Some((tab_id, seq)));
                }
            }
        });
    });

    // Zero-lag, single-flight coalescing native in-process Typst 0.15.1 preview trigger for
    // `tab_id`: strictly O(1) on the UI thread, enqueuing only the newest snapshot and kicking
    // the root-owned worker dispatcher above when idle.
    let start_typst_preview_for_tab_mode =
        move |tab_id: workbench::TabId, source: String, interactive_fast: bool| {
            // Strict zero-activity guard: never enqueue compilation for a hibernated workspace.
            if !wb.with_untracked(|w| w.is_tab_in_active_workspace(tab_id)) {
                return;
            }
            // Cancel any pending idle HiDPI sharpen pass while a newer edit is in flight.
            inproc_hidpi_seq.update(|s| *s = s.wrapping_add(1));

            // Only flip `compiling = true` / mutate reactive preview signals when no pages exist
            // yet, avoiding wasted preview DOM re-renders on every live keystroke!
            let needs_initial_flag = preview_area.with_untracked(|p| {
                p.typst_states
                    .get(&tab_id)
                    .is_none_or(|e| !e.in_process_active || e.pages.is_empty())
            });
            if needs_initial_flag {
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
            }

            inproc_pending.update(|map| {
                map.insert(tab_id, (source, interactive_fast));
            });
            if !inproc_worker_running.get_untracked() {
                inproc_worker_running.set(true);
                inproc_kick_rev.update(|r| *r = r.wrapping_add(1));
            }
        };

    let start_typst_preview_for_tab = move |tab_id: workbench::TabId, source: String| {
        start_typst_preview_for_tab_mode(tab_id, source, false);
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

    let clamp_editor_popover = move |x: f32, y: f32, w: f32, h: f32| -> (f32, f32) {
        let (vw, vh) = root_viewport_size.get_untracked();
        let rail_w = (f32::from(typst_icon_size_px.get_untracked()) + 20.0).clamp(44.0, 58.0);
        let left_chrome = if active_panel.get_untracked().is_some() {
            rail_w + sidebar_width_px.get_untracked() + 8.0
        } else {
            rail_w + 8.0
        };
        clamp_popover_anchor(x, y, w, h, left_chrome, vw, vh)
    };

    // Opens the Full NSH Color Picker Popover for any color literal (`rgb(...)`,
    // `rgba(...)`, `#hex`, `hsl(...)`, `oklch(...)`, `luma(...)`) covering `byte_offset`.
    let open_color_picker_at_byte = move |byte_offset: usize, x: f32, y: f32| -> bool {
        let (clamped_x, clamped_y) = clamp_editor_popover(x, y, 332.0, 420.0);
        let src = buffer_text.get_untracked();
        if let Some(m) = find_color_match_at_byte(&src, byte_offset) {
            let mut st = ColorPickerState {
                open: true,
                x: clamped_x,
                y: clamped_y,
                byte_start: m.byte_start,
                byte_end: m.byte_end,
                original_literal: m.raw,
                orig_rgb: (m.rgba.r, m.rgba.g, m.rgba.b),
                orig_a: m.rgba.a,
                r: m.rgba.r,
                g: m.rgba.g,
                b: m.rgba.b,
                a: m.rgba.a,
                hex_input: String::new(),
            };
            st.set_rgba(m.rgba.r, m.rgba.g, m.rgba.b, m.rgba.a);
            color_picker_state.set(st);
            return true;
        }
        if active_lang.get_untracked().as_str() != "typst" {
            return false;
        }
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
            x: clamped_x,
            y: clamped_y,
            byte_start: sw.byte_start,
            byte_end: sw.byte_end,
            original_literal: orig_lit,
            orig_rgb: (sw.r, sw.g, sw.b),
            orig_a: 255,
            r: sw.r,
            g: sw.g,
            b: sw.b,
            a: 255,
            hex_input: String::new(),
        };
        st.set_rgba(sw.r, sw.g, sw.b, 255);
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
        let prev_active = preview_area.with_untracked(|p| p.active_source_id);
        let switched_tab = prev_active != Some(tab_id);
        if switched_tab {
            if let Some(prev_id) = prev_active {
                let cur_y = preview_scroll_y.get_untracked();
                preview_tab_scroll_y.update(|m| {
                    m.insert(prev_id, cur_y);
                });
                // Release high-DPI bands and off-screen RGBA buffers on the tab we just left so
                // switching between multiple Typst previews keeps RAM strictly bounded.
                let keep_pg = preview_current_page.get_untracked();
                preview_area.update(|p| {
                    if let Some(entry) = p.typst_states.get_mut(&prev_id) {
                        for (idx, pg) in entry.pages.iter_mut().enumerate() {
                            pg.crisp_band = None;
                            if idx != keep_pg {
                                pg.evict_rgba_buffers();
                            }
                        }
                    }
                });
            }
            preview_selection.set(PreviewSelectionState::default());
        }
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
                let needs_compile =
                    cached.pages.is_empty() && !cached.compiling && cached.error_text.is_none();
                typst_live.set(cached);
                if switched_tab {
                    let restored_y = preview_tab_scroll_y
                        .with_untracked(|m| m.get(&tab_id).copied().unwrap_or(0.0));
                    preview_scroll_y.set(restored_y);
                    preview_scroll_ref
                        .scroll_to(nsh_core::geometry::point(px(0.0), px(restored_y)), false);
                }
                if needs_compile {
                    let src = if active_tab_id.get_untracked() == Some(tab_id) {
                        buffer_text.get_untracked()
                    } else {
                        wb.with_untracked(|w| {
                            w.tabs
                                .iter()
                                .find(|t| t.id == tab_id)
                                .map(|t| t.content.clone())
                                .unwrap_or_default()
                        })
                    };
                    start_typst_preview_for_tab(tab_id, src);
                }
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
        preview_tab_scroll_y.update(|m| {
            m.remove(&tab_id);
        });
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
                let restored_y = preview_tab_scroll_y
                    .with_untracked(|m| m.get(&next_tab.source_tab_id).copied().unwrap_or(0.0));
                preview_scroll_y.set(restored_y);
                preview_scroll_ref
                    .scroll_to(nsh_core::geometry::point(px(0.0), px(restored_y)), false);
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
                let prev_active = preview_area.with_untracked(|p| p.active_source_id);
                let switched_tab = prev_active != Some(tid);
                if switched_tab {
                    if let Some(prev_id) = prev_active {
                        let cur_y = preview_scroll_y.get_untracked();
                        preview_tab_scroll_y.update(|m| {
                            m.insert(prev_id, cur_y);
                        });
                        let keep_pg = preview_current_page.get_untracked();
                        preview_area.update(|p| {
                            if let Some(entry) = p.typst_states.get_mut(&prev_id) {
                                for (idx, pg) in entry.pages.iter_mut().enumerate() {
                                    pg.crisp_band = None;
                                    if idx != keep_pg {
                                        pg.evict_rgba_buffers();
                                    }
                                }
                            }
                        });
                    }
                    preview_selection.set(PreviewSelectionState::default());
                }
                preview_area.update(|p| {
                    p.open_or_focus(tid, title.clone(), PreviewKind::Typst);
                });
                let cached = preview_area.with_untracked(|p| p.typst_state_for(tid));
                typst_live.set(cached);
                if switched_tab {
                    let restored_y = preview_tab_scroll_y
                        .with_untracked(|m| m.get(&tid).copied().unwrap_or(0.0));
                    preview_scroll_y.set(restored_y);
                    preview_scroll_ref
                        .scroll_to(nsh_core::geometry::point(px(0.0), px(restored_y)), false);
                }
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
        let profile_key = match input_profile.get_untracked() {
            InputProfile::Standard => "standard",
            InputProfile::Modal => "modal",
            InputProfile::Hybrid => "hybrid",
        };
        services.with_mut(|mut s| {
            let fam = editor_font_family.get_untracked();
            s.user_settings.editor_font_family = if fam.trim().is_empty() {
                "Maple Mono NF".to_owned()
            } else {
                fam.trim().to_owned()
            };
            s.user_settings.editor_font_size_x10 =
                (editor_font_size.get_untracked() * 10.0).round() as u32;
            s.user_settings.auto_pairs_enabled = auto_pairs_enabled.get_untracked();
            s.user_settings.git_blame_enabled = git_blame_enabled.get_untracked();
            s.user_settings.focus_dim_enabled = focus_dim_enabled.get_untracked();
            s.user_settings.input_profile = profile_key.to_owned();
            s.user_settings.typst_auto_compile = typst_auto_compile.get_untracked();
            s.user_settings.markdown_auto_preview = markdown_auto_preview.get_untracked();
            s.user_settings.sticky_scroll_enabled = sticky_scroll_enabled.get_untracked();
            s.user_settings.auto_highlight_word_enabled =
                auto_highlight_word_enabled.get_untracked();
            s.user_settings.rainbow_brackets_enabled = rainbow_brackets_enabled.get_untracked();
            s.user_settings.minimap_enabled = minimap_enabled.get_untracked();
            s.user_settings.color_swatches_enabled = color_swatches_enabled.get_untracked();
            s.user_settings.local_history_enabled = local_history_enabled.get_untracked();
            s.user_settings.explorer_hide_binaries = explorer_hide_binaries.get_untracked();
            s.user_settings.scroll_beyond_last_line = scroll_beyond_last_line.get_untracked();
            s.user_settings.scroll_beyond_last_line_count =
                scroll_beyond_last_line_count.get_untracked();
            s.user_settings.current_line_style =
                current_line_style.get_untracked().as_id().to_owned();
            s.save_editor_preferences(
                word_wrap.get_untracked(),
                spell_check_enabled.get_untracked(),
                show_whitespaces.get_untracked(),
                show_line_numbers.get_untracked(),
            );
        });
        persist_session_state(SessionSaveScope::SameWorkspace);
    };

    let open_or_refresh_typst_assist = move |force_open: bool| {
        let source = buffer_text.get_untracked();
        let cursor_pos = editor_ref
            .api::<EditorApi>()
            .and_then(|api| api.selections().last().map(|s| s.head))
            .unwrap_or_default();
        let cursor_byte = utf16_pos_to_byte_offset(&source, cursor_pos.line, cursor_pos.column);
        let cursor_ctx = detect_typst_context(&source, cursor_byte);
        let pkg_ctx = detect_package_import_context(&source, cursor_byte);
        let prefix = extract_identifier_at_end(&source[..cursor_byte]).unwrap_or_default();
        let bibs = typst_bib_entries.get_untracked();
        let user_snips = services.with(|s| s.user_typst_snippets.clone());
        if pkg_ctx.is_some() && !universe_sync_started.get_untracked() {
            universe_sync_started.set(true);
            let gate = services.with(|s| s.net_gate.clone());
            spawn(async move {
                let _ = blocking(move || sync_typst_universe_index_online(&gate)).await;
            });
        }
        if force_open {
            typst_assist.update(|a| {
                a.open = true;
                a.query = if pkg_ctx.is_some() {
                    String::new()
                } else {
                    prefix.clone()
                };
                a.selected_index = 0;
                a.cursor_ctx = cursor_ctx;
                a.bib_entries = bibs;
                a.user_snippets = user_snips;
                a.package_ctx = pkg_ctx.clone();
            });
        } else if typst_assist.with_untracked(|a| a.open) {
            let was_package_mode = typst_assist.with_untracked(|a| a.package_ctx.is_some());
            if was_package_mode && pkg_ctx.is_none() {
                typst_assist.update(|a| {
                    a.open = false;
                    a.package_ctx = None;
                });
                return;
            }
            typst_assist.update(|a| {
                a.query = if pkg_ctx.is_some() {
                    String::new()
                } else {
                    prefix.clone()
                };
                a.selected_index = 0;
                a.cursor_ctx = cursor_ctx;
                a.bib_entries = bibs;
                a.user_snippets = user_snips;
                a.package_ctx = pkg_ctx.clone();
            });
        } else {
            return;
        }
        if pkg_ctx.is_some() {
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

    // Root-owned debounced off-thread document analysis: updates `analysis_text`, `rope_state`,
    // and Tinymist LSP sync 160 ms after typing pauses so keystrokes stay <1 ms on the UI thread
    // and unmounting sidebar/popover buttons NEVER cancel the pending analysis timer.
    let services_for_analysis = services;
    effect(move || {
        let seq = analysis_seq.get();
        if seq == 0 {
            return;
        }
        let sync_typst_lsp = analysis_pending_lsp.get_untracked();
        spawn(async move {
            timer(Duration::from_millis(160)).await;
            if analysis_seq.get_untracked() != seq {
                return;
            }
            let next = buffer_text.get_untracked();
            if analysis_text.with_untracked(|cur| cur != &next) {
                analysis_text.set(next.clone());
            }
            let lsp_handle = if sync_typst_lsp {
                services_for_analysis.with_mut(|mut s| s.take_typst_lsp_sync_handle())
            } else {
                None
            };
            let rope_opt = blocking(move || {
                if let Some((lsp, uri, version, is_open)) = lsp_handle {
                    if is_open {
                        lsp.did_open(&uri, &next);
                    } else {
                        lsp.did_change(&uri, version, &next);
                    }
                }
                Rope::from_text(&next)
            })
            .await
            .ok();
            if analysis_seq.get_untracked() == seq
                && let Some(rope) = rope_opt
            {
                rope_state.set(rope);
            }
        });
    });

    let schedule_idle_analysis = move |_next: String, sync_typst_lsp: bool| {
        analysis_pending_lsp.set(sync_typst_lsp);
        analysis_seq.update(|s| *s = s.wrapping_add(1));
    };

    // Immediate analysis flush used by explicit programmatic edits (spelling fix, format, etc.)
    // so downstream analytics update without waiting for the typing debounce window.
    let flush_analysis_now = move |next: String| {
        analysis_pending_lsp.set(false);
        analysis_seq.update(|s| *s = s.wrapping_add(1));
        if analysis_text.with_untracked(|cur| cur != &next) {
            analysis_text.set(next.clone());
        }
        rope_state.set(Rope::from_text(&next));
    };

    // Fast keystroke handler invoked directly by `editor().on_change(...)`:
    // Keeps UI-thread work strictly O(1): zero synchronous Rope rebuild, zero synchronous spell
    // checking, zero synchronous Git diff, zero synchronous outline/decoration scans, and 0 ms
    // single-flight coalesced Typst preview compilation!
    let services_for_edit = services;
    let on_editor_text_changed = move |next: String, status: &'static str| {
        buffer_text.set(next.clone());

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
        let is_typst = active_lang.get_untracked().as_str() == "typst";
        schedule_idle_analysis(next.clone(), is_typst);

        if is_typst && typst_assist.with_untracked(|a| a.open) {
            open_or_refresh_typst_assist(false);
        }
        if is_typst && services_for_edit.with(|s| s.user_settings.typst_auto_compile) {
            if let Some(tid) = active_tab_id.get_untracked()
                && preview_area.with_untracked(|p| p.has_tab(tid))
            {
                start_typst_preview_for_tab_mode(tid, next.clone(), true);
            }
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
        if toast_status.get_untracked().as_str() != status {
            toast_status.set(SharedString::from(status));
        }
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
        on_editor_text_changed(next.clone(), status);
        flush_analysis_now(next);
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
            on_editor_text_changed(updated.clone(), "Applied spelling suggestion");
            flush_analysis_now(updated);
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
            let prev_offset = api.scroll_offset();
            if smooth_scrolling.get_untracked() {
                // Probe NSH's exact fold/soft-wrap/block-aware centered offset inside `batch` and
                // restore `prev_offset` before reactive effects flush so no intermediate snap frame
                // or `editor_top_line` flicker ever occurs before `pump_smooth_scroll` glides there.
                let raw_dest_y = batch(|| {
                    api.set_selections(vec![EditorSelection::caret(pos)]);
                    api.reveal_position(pos, true);
                    let y = api.scroll_offset().y.0;
                    api.set_scroll_offset(prev_offset);
                    y
                });
                let max_y = editor_scroll_max_y.get_untracked().max(raw_dest_y);
                let dest_y = raw_dest_y.clamp(0.0, max_y);
                if (dest_y - prev_offset.y.0).abs() > 0.5 {
                    smooth_scroll.update(|st| {
                        st.visual_y = prev_offset.y.0;
                        st.record_programmatic_scroll(prev_offset.y.0, max_y);
                        st.scroll_smoothly_to(dest_y, max_y);
                    });
                    pump_smooth_scroll();
                } else {
                    smooth_scroll.update(|st| {
                        st.cancel_on_external_scroll(prev_offset.y.0, max_y);
                    });
                    api.reveal_position(pos, true);
                }
            } else {
                api.set_selections(vec![EditorSelection::caret(pos)]);
                api.reveal_position(pos, true);
            }
            api.focus();
            let ed_anim = editor_ref;
            let mode = MotionMode::resolve(
                cursor_motion_enabled.get_untracked(),
                big_file_status.with_untracked(|b| b.is_big_file),
                reduce_motion(),
            );
            let style = cursor_motion_style.get_untracked();
            let speed_pct = cursor_motion_speed_pct.get_untracked();
            spawn(async move {
                next_frame().await;
                cursor_rig.sync_from_editor(ed_anim, style, speed_pct, mode);
            });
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
                let ranges = session.active_ranges();
                if !ranges.is_empty() {
                    let sels: Vec<EditorSelection> = ranges
                        .into_iter()
                        .map(|(sel_s, sel_e)| {
                            let p_start = byte_offset_to_utf16_pos(&updated, sel_s);
                            let p_end = byte_offset_to_utf16_pos(&updated, sel_e);
                            EditorSelection::new(p_start, p_end)
                        })
                        .collect();
                    api.set_selections(sels);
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
        let active_lang_now = active_lang.get_untracked();
        let is_typst_now = is_typst_document(active_lang_now.as_str(), &active_title);
        let is_markdown_now = !is_typst_now && is_markdown_language(active_lang_now.as_str());
        let (misspelled_word, suggestions) = if spell_check_enabled.get_untracked() {
            if let Some(issue) = live_spell_issues.with_untracked(|list| {
                list.iter()
                    .find(|i| {
                        i.line == pos.line && pos.column >= i.start_col && pos.column <= i.end_col
                    })
                    .cloned()
            }) {
                (
                    Some(WordSpanAtCursor {
                        word: issue.word,
                        line: issue.line,
                        start_col: issue.start_col,
                        end_col: issue.end_col,
                        byte_start: issue.byte_start,
                        byte_end: issue.byte_end,
                    }),
                    issue.suggestions,
                )
            } else if let Some(word_span) =
                SpellChecker::word_at_position(&buf, pos.line, pos.column)
            {
                let is_ok = services.with(|s| {
                    s.spell_checker
                        .is_correct_for_language(&word_span.word, active_lang_now.as_str())
                });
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
        let (vw, vh) = root_viewport_size.get_untracked();
        let anchor_display = begin_select_anchor
            .get_untracked()
            .map(|p| (p.line.saturating_add(1), p.column.saturating_add(1)));
        context_menu.set(EditorContextMenuState {
            open: true,
            x,
            y,
            viewport_w: vw,
            viewport_h: vh,
            misspelled_word,
            suggestions,
            has_selection: !sel.is_empty(),
            selected_text: sel,
            selection_words: sel_stats.words,
            selection_chars: sel_stats.chars,
            begin_select_anchor: anchor_display,
            is_typst: is_typst_now,
            is_markdown: is_markdown_now,
            codemap_visible: minimap_enabled.get_untracked(),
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
        persist_session_state(SessionSaveScope::SameWorkspace);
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
        persist_session_state(SessionSaveScope::WorkspaceSwitched);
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

    let resolve_motion_mode = move || -> MotionMode {
        MotionMode::resolve(
            cursor_motion_enabled.get_untracked(),
            big_file_status.with_untracked(|b| b.is_big_file),
            reduce_motion(),
        )
    };

    // Reset cursor trail anchor when switching tabs so stale coords never sweep across files.
    effect(move || {
        let _ = active_tab_id.get();
        cursor_rig.reset();
    });

    // --- Power-Tool Coordinators (Git Gutter/Blame, Fuzzy Picker, Workspace Replace, Diagnostics, Surround) ---
    let refresh_git_workspace_and_buffer = move || {
        let ws_root = services.with(|s| s.workspace_root.clone());
        let active_path = wb.with_untracked(|w| {
            w.active_tab().and_then(|t| match &t.kind {
                TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                _ => None,
            })
        });
        let live_src = buffer_text.get_untracked();
        spawn(async move {
            let ws_for_bg = ws_root.clone();
            let path_for_bg = active_path.clone();
            let result = blocking(move || {
                let summary = inspect_workspace_git_summary(&ws_for_bg);
                let (head_txt, hunks, blame) = if let Some(ref fp) = path_for_bg {
                    let head = head_file_content(&ws_for_bg, fp);
                    let hunks = head
                        .as_deref()
                        .map_or_else(Vec::new, |h| compute_gutter_hunks(h, &live_src));
                    let blame = file_blame_lines(&ws_for_bg, fp);
                    (head, hunks, blame)
                } else {
                    (None, Vec::new(), HashMap::new())
                };
                (summary, head_txt, hunks, blame)
            })
            .await;
            if let Ok((summary, head_txt, hunks, blame)) = result {
                git_file_badges.set(summary.file_badges.clone());
                git_summary.set(summary);
                active_head_text.set(head_txt);
                active_git_hunks.set(hunks);
                active_git_blame.set(blame);
            }
        });
    };

    // Re-sync Git status, gutter hunks, and blame when switching tabs or opening a folder.
    effect(move || {
        let _ = workspace_root_rev.get();
        let _ = active_tab_id.get();
        refresh_git_workspace_and_buffer();
    });

    // Off-thread recomputation of Git gutter diff hunks against cached HEAD text fed by
    // debounced `analysis_text` so typing never runs a full-document diff on the UI thread.
    effect(move || {
        if big_file_status.with(|b| b.is_big_file) {
            if !active_git_hunks.with_untracked(Vec::is_empty) {
                active_git_hunks.set(Vec::new());
            }
            return;
        }
        let Some(head) = active_head_text.get() else {
            if !active_git_hunks.with_untracked(Vec::is_empty) {
                active_git_hunks.set(Vec::new());
            }
            return;
        };
        let src = analysis_text.get();
        let seq = git_hunk_job_seq.get_untracked().wrapping_add(1);
        git_hunk_job_seq.set(seq);
        spawn(async move {
            let hunks = blocking(move || compute_gutter_hunks(&head, &src))
                .await
                .unwrap_or_default();
            if git_hunk_job_seq.get_untracked() == seq
                && active_git_hunks.with_untracked(|cur| *cur != hunks)
            {
                active_git_hunks.set(hunks);
            }
        });
    });

    let update_fuzzy_picker_preview = move |idx: usize| {
        let entry_opt = fuzzy_picker.with_untracked(|s| s.entries.get(idx).cloned());
        let Some(entry) = entry_opt else {
            fuzzy_picker.update(|s| {
                s.preview_title.clear();
                s.preview_lines.clear();
                s.preview_highlight_line = 0;
            });
            return;
        };
        let highlight_line = entry.line_1based;
        let preview_title = if entry.subtitle.is_empty() {
            entry.title.clone()
        } else {
            format!("{}: {}", entry.title, entry.subtitle)
        };
        if let Some(tid) = entry.tab_id {
            let content_opt = wb.with_untracked(|w| {
                w.tabs
                    .iter()
                    .find(|t| t.id == TabId(tid))
                    .map(|t| t.content.clone())
            });
            if let Some(content) = content_opt {
                let all_lines: Vec<&str> = content.lines().collect();
                let center = highlight_line.max(1);
                let start_1 = center.saturating_sub(14).max(1);
                let end_1 = (start_1 + 36).min(all_lines.len().max(1));
                let preview_lines: Vec<(usize, String)> = all_lines
                    .iter()
                    .enumerate()
                    .skip(start_1.saturating_sub(1))
                    .take(end_1.saturating_sub(start_1) + 1)
                    .map(|(i, l)| (i + 1, (*l).to_owned()))
                    .collect();
                fuzzy_picker.update(|s| {
                    s.preview_title = preview_title;
                    s.preview_lines = preview_lines;
                    s.preview_highlight_line = highlight_line;
                });
                return;
            }
        }
        if let Some(path) = entry.file_path {
            let center = highlight_line.max(1);
            spawn(async move {
                let lines_res =
                    blocking(move || read_file_preview_excerpt(&path, center, 16)).await;
                if let Ok(lines) = lines_res {
                    fuzzy_picker.update(|s| {
                        s.preview_title = preview_title;
                        s.preview_lines = lines;
                        s.preview_highlight_line = highlight_line;
                    });
                }
            });
        } else {
            let content = buffer_text.get_untracked();
            let all_lines: Vec<&str> = content.lines().collect();
            let center = highlight_line.max(1);
            let start_1 = center.saturating_sub(14).max(1);
            let preview_lines: Vec<(usize, String)> = all_lines
                .iter()
                .enumerate()
                .skip(start_1.saturating_sub(1))
                .take(36)
                .map(|(i, l)| (i + 1, (*l).to_owned()))
                .collect();
            fuzzy_picker.update(|s| {
                s.preview_title = preview_title;
                s.preview_lines = preview_lines;
                s.preview_highlight_line = highlight_line;
            });
        }
    };

    let populate_fuzzy_picker = move |tab: FuzzyPickerTab, query: String| match tab {
        FuzzyPickerTab::Files => {
            let files = workspace_file_index.get_untracked();
            let hits = fuzzy_filter_files(&files, &query, 120);
            let entries: Vec<FuzzyPickerEntry> = hits
                .into_iter()
                .map(|hit| {
                    let badge = hit
                        .entry
                        .abs_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map_or_else(String::new, |ext| format!(".{ext}"));
                    FuzzyPickerEntry {
                        id: format!("file:{}", hit.entry.rel_path),
                        title: hit.entry.file_name,
                        subtitle: hit.entry.rel_path,
                        badge,
                        file_path: Some(hit.entry.abs_path),
                        tab_id: None,
                        line_1based: 1,
                    }
                })
                .collect();
            fuzzy_picker.update(|s| {
                s.entries = entries;
                s.selected_idx = 0;
                s.clamp_selection();
            });
            update_fuzzy_picker_preview(0);
        }
        FuzzyPickerTab::Grep => {
            let trimmed = query.trim().to_owned();
            if trimmed.is_empty() {
                fuzzy_picker.update(|s| {
                    s.entries.clear();
                    s.selected_idx = 0;
                    s.preview_title.clear();
                    s.preview_lines.clear();
                    s.preview_highlight_line = 0;
                });
                return;
            }
            let ws_root = services.with(|s| s.workspace_root.clone());
            let expected_query = query;
            spawn(async move {
                let q_bg = trimmed.clone();
                let hits_res = blocking(move || live_grep_workspace(&ws_root, &q_bg, 120)).await;
                if let Ok(hits) = hits_res {
                    let still_same = fuzzy_picker.with_untracked(|s| {
                        s.open && s.tab == FuzzyPickerTab::Grep && s.query == expected_query
                    });
                    if !still_same {
                        return;
                    }
                    let entries: Vec<FuzzyPickerEntry> = hits
                        .into_iter()
                        .map(|h| FuzzyPickerEntry {
                            id: format!("grep:{}:{}:{}", h.rel_path, h.line_number, h.col_number),
                            title: h.line_text.trim().to_owned(),
                            subtitle: format!("{}:{}", h.rel_path, h.line_number),
                            badge: format!("L{}", h.line_number),
                            file_path: Some(h.abs_path),
                            tab_id: None,
                            line_1based: h.line_number,
                        })
                        .collect();
                    fuzzy_picker.update(|s| {
                        s.entries = entries;
                        s.selected_idx = 0;
                    });
                    update_fuzzy_picker_preview(0);
                }
            });
        }
        FuzzyPickerTab::Buffers => {
            let mut entries: Vec<(i32, FuzzyPickerEntry)> = wb.with_untracked(|w| {
                w.tabs
                    .iter()
                    .filter_map(|t| {
                        let path_opt = match &t.kind {
                            TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                            _ => None,
                        };
                        let subtitle = path_opt
                            .as_deref()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| t.language.clone());
                        let score = if query.trim().is_empty() {
                            100
                        } else {
                            fuzzy_score_match(&query, &format!("{} {subtitle}", t.title))
                                .map(|(sc, _)| sc)?
                        };
                        Some((
                            score,
                            FuzzyPickerEntry {
                                id: format!("buf:{}", t.id.0),
                                title: t.title.clone(),
                                subtitle,
                                badge: if t.dirty {
                                    format!("{}*", t.language)
                                } else {
                                    t.language.clone()
                                },
                                file_path: path_opt,
                                tab_id: Some(t.id.0),
                                line_1based: 1,
                            },
                        ))
                    })
                    .collect()
            });
            entries.sort_by_key(|a| std::cmp::Reverse(a.0));
            fuzzy_picker.update(|s| {
                s.entries = entries.into_iter().map(|(_, e)| e).collect();
                s.selected_idx = 0;
                s.clamp_selection();
            });
            update_fuzzy_picker_preview(0);
        }
        FuzzyPickerTab::Symbols => {
            let src = buffer_text.get_untracked();
            let lang = active_lang.get_untracked();
            let active_path = wb.with_untracked(|w| {
                w.active_tab().and_then(|t| match &t.kind {
                    TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                    _ => None,
                })
            });
            let symbols = extract_outline(&src, lang.as_str());
            let mut scored: Vec<(i32, FuzzyPickerEntry)> = symbols
                .into_iter()
                .filter_map(|sym| {
                    let score = if query.trim().is_empty() {
                        100
                    } else {
                        fuzzy_score_match(&query, &sym.name).map(|(sc, _)| sc)?
                    };
                    let line_1 = sym.start_line.saturating_add(1);
                    let badge = format!("{:?}", sym.kind);
                    Some((
                        score,
                        FuzzyPickerEntry {
                            id: format!("sym:{}:{line_1}", sym.name),
                            title: sym.name,
                            subtitle: format!("Line {line_1}"),
                            badge,
                            file_path: active_path.clone(),
                            tab_id: active_tab_id.get_untracked().map(|id| id.0),
                            line_1based: line_1,
                        },
                    ))
                })
                .collect();
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
            fuzzy_picker.update(|s| {
                s.entries = scored.into_iter().map(|(_, e)| e).collect();
                s.selected_idx = 0;
                s.clamp_selection();
            });
            update_fuzzy_picker_preview(0);
        }
        FuzzyPickerTab::Git => {
            let ws_root = services.with(|s| s.workspace_root.clone());
            let badges = git_file_badges.get_untracked();
            let mut scored: Vec<(i32, FuzzyPickerEntry)> = badges
                .into_iter()
                .filter_map(|(abs_path, badge)| {
                    let rel = abs_path
                        .strip_prefix(&ws_root)
                        .unwrap_or(&abs_path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let file_name = abs_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&rel)
                        .to_owned();
                    let score = if query.trim().is_empty() {
                        100
                    } else {
                        fuzzy_score_match(&query, &rel).map(|(sc, _)| sc)?
                    };
                    Some((
                        score,
                        FuzzyPickerEntry {
                            id: format!("git:{rel}"),
                            title: file_name,
                            subtitle: rel,
                            badge: badge.code().to_owned(),
                            file_path: Some(abs_path),
                            tab_id: None,
                            line_1based: 1,
                        },
                    ))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.subtitle.cmp(&b.1.subtitle)));
            fuzzy_picker.update(|s| {
                s.entries = scored.into_iter().map(|(_, e)| e).collect();
                s.selected_idx = 0;
            });
            update_fuzzy_picker_preview(0);
        }
    };

    let open_fuzzy_picker = move |tab: FuzzyPickerTab| {
        quick_open.set(false);
        if settings_fallback_open.get_untracked() {
            settings_fallback_open.set(false);
            settings_open.set(false);
        }
        workspace_replace.update(|g| g.open = false);
        fuzzy_picker_query.set(String::new());
        fuzzy_picker.update(|s| {
            s.open = true;
            s.animate_open = cursor_motion_enabled.get_untracked();
            s.tab = tab;
            s.query.clear();
            s.selected_idx = 0;
        });
        if tab == FuzzyPickerTab::Files {
            let ws_root = services.with(|s| s.workspace_root.clone());
            spawn(async move {
                let indexed = blocking(move || index_workspace_files(&ws_root, 6_000)).await;
                if let Ok(files) = indexed {
                    workspace_file_index.set(files);
                    let cur_q = fuzzy_picker.with_untracked(|s| s.query.clone());
                    if fuzzy_picker.with_untracked(|s| s.open && s.tab == FuzzyPickerTab::Files) {
                        populate_fuzzy_picker(FuzzyPickerTab::Files, cur_q);
                    }
                }
            });
        }
        populate_fuzzy_picker(tab, String::new());
    };

    let build_replace_query = move || -> WorkspaceReplaceQuery {
        let (case_sensitive, use_regex) =
            workspace_replace.with_untracked(|g| (g.case_sensitive, g.use_regex));
        WorkspaceReplaceQuery {
            pattern: replace_find_pattern.get_untracked(),
            replacement: replace_with_text.get_untracked(),
            case_sensitive,
            use_regex,
            include_glob: replace_include_globs.get_untracked(),
            exclude_glob: replace_exclude_globs.get_untracked(),
        }
    };

    let run_workspace_replace_preview = move || {
        let query = build_replace_query();
        if query.pattern.is_empty() {
            workspace_replace.update(|g| {
                g.files.clear();
                g.status_message = "Enter a search pattern to preview matches.".to_owned();
            });
            return;
        }
        let ws_root = services.with(|s| s.workspace_root.clone());
        workspace_replace.update(|g| g.status_message = "Scanning workspace files...".to_owned());
        spawn(async move {
            let res = blocking(move || preview_workspace_replace(&ws_root, &query, 400)).await;
            match res {
                Ok(Ok(previews)) => {
                    let file_count = previews.len();
                    let match_count: usize = previews.iter().map(|p| p.total_matches).sum();
                    let entries: Vec<WorkspaceReplaceFileEntry> = previews
                        .into_iter()
                        .map(|p| WorkspaceReplaceFileEntry {
                            rel_path: p.rel_path,
                            abs_path: p.abs_path,
                            match_count: p.total_matches,
                            selected: p.selected,
                            diffs: p
                                .lines
                                .into_iter()
                                .map(|l| WorkspaceReplaceLineDiff {
                                    line_number: l.line_number,
                                    before: l.before,
                                    after: l.after,
                                })
                                .collect(),
                        })
                        .collect();
                    workspace_replace.update(|g| {
                        g.files = entries;
                        g.status_message = format!(
                            "Preview ready: {match_count} matches across {file_count} files."
                        );
                    });
                }
                Ok(Err(err)) => {
                    workspace_replace.update(|g| {
                        g.files.clear();
                        g.status_message = format!("Invalid pattern: {err}");
                    });
                }
                Err(err) => {
                    workspace_replace.update(|g| {
                        g.status_message = format!("Search task failed: {err}");
                    });
                }
            }
        });
    };

    let run_workspace_replace_apply = move || {
        let query = build_replace_query();
        let selected_previews: Vec<FileReplacePreview> = workspace_replace.with_untracked(|g| {
            g.files
                .iter()
                .filter(|f| f.selected)
                .map(|f| FileReplacePreview {
                    rel_path: f.rel_path.clone(),
                    abs_path: f.abs_path.clone(),
                    total_matches: f.match_count,
                    lines: Vec::new(),
                    selected: true,
                })
                .collect()
        });
        if selected_previews.is_empty() {
            workspace_replace
                .update(|g| g.status_message = "No files checked for replacement.".to_owned());
            return;
        }
        let updated_paths: Vec<PathBuf> = selected_previews
            .iter()
            .map(|p| p.abs_path.clone())
            .collect();
        spawn(async move {
            let res = blocking(move || apply_workspace_replace(&selected_previews, &query)).await;
            if let Ok(summary) = res {
                // Reload any currently open tab whose file was modified on disk.
                for path in &updated_paths {
                    if let Ok(bytes) = std::fs::read(path) {
                        let decoded = decode_bytes(&bytes).text;
                        let path_str = path.to_string_lossy().into_owned();
                        let mut active_reloaded = false;
                        wb.update(|w| {
                            let active_id = w.active_tab().map(|t| t.id);
                            for tab in &mut w.tabs {
                                if matches!(&tab.kind, TabKind::File { path: Some(p) } if *p == path_str)
                                {
                                    tab.content = decoded.clone();
                                    tab.dirty = false;
                                    if Some(tab.id) == active_id {
                                        active_reloaded = true;
                                    }
                                }
                            }
                        });
                        if active_reloaded {
                            if let Some(api) = editor_ref.api::<EditorApi>() {
                                api.set_value(decoded.clone());
                            }
                            buffer_text.set(decoded.clone());
                            rope_state.set(Rope::from_text(&decoded));
                        }
                    }
                }
                let msg = if summary.errors.is_empty() {
                    format!(
                        "Replaced {} matches across {} files.",
                        summary.total_replacements, summary.files_updated
                    )
                } else {
                    format!(
                        "Replaced {} matches across {} files ({} errors).",
                        summary.total_replacements,
                        summary.files_updated,
                        summary.errors.len()
                    )
                };
                workspace_replace.update(|g| g.status_message = msg.clone());
                toast_status.set(SharedString::from(msg));
                run_workspace_replace_preview();
                refresh_git_workspace_and_buffer();
            }
        });
    };

    let refresh_diagnostics_items = move || {
        let active_title = wb.with_untracked(|w| {
            w.active_tab()
                .map_or_else(|| "buffer".to_owned(), |t| t.title.clone())
        });
        let active_path = wb.with_untracked(|w| {
            w.active_tab().and_then(|t| match &t.kind {
                TabKind::File { path: Some(p) } => Some(PathBuf::from(p)),
                _ => None,
            })
        });
        let mut base_items = Vec::<DiagnosticsItem>::new();

        // 1. Typst compiler errors & diagnostics
        typst_live.with_untracked(|st| {
            if let Some(ref err) = st.error_text
                && !err.trim().is_empty()
            {
                base_items.push(DiagnosticsItem {
                    id: "typst-err-main".to_owned(),
                    severity: DiagnosticsSeverity::Error,
                    file_label: active_title.clone(),
                    file_path: active_path.clone(),
                    line_1based: 1,
                    col_1based: 1,
                    message: err.lines().next().unwrap_or(err).trim().to_owned(),
                });
            }
            for (idx, line) in st.diagnostic_lines.iter().take(60).enumerate() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let severity = if trimmed.to_ascii_lowercase().contains("warn") {
                    DiagnosticsSeverity::Warning
                } else {
                    DiagnosticsSeverity::Error
                };
                base_items.push(DiagnosticsItem {
                    id: format!("typst-diag-{idx}"),
                    severity,
                    file_label: active_title.clone(),
                    file_path: active_path.clone(),
                    line_1based: 1,
                    col_1based: 1,
                    message: trimmed.to_owned(),
                });
            }
        });

        // 2. Live offline spell issues
        for (idx, issue) in live_spell_issues
            .get_untracked()
            .into_iter()
            .take(80)
            .enumerate()
        {
            base_items.push(DiagnosticsItem {
                id: format!("spell-{idx}-{}-{}", issue.line, issue.start_col),
                severity: DiagnosticsSeverity::Warning,
                file_label: active_title.clone(),
                file_path: active_path.clone(),
                line_1based: issue.line.saturating_add(1),
                col_1based: issue.start_col.saturating_add(1),
                message: format!("Possible typo: \"{}\"", issue.word),
            });
        }

        // 3. Active buffer TODO / FIXME / HACK / WARN / PERF / NOTE annotations
        let src = buffer_text.get_untracked();
        if src.len() < BIG_FILE_BYTES_THRESHOLD {
            for (idx, todo) in scan_buffer_todos(&src).into_iter().take(120).enumerate() {
                let sev = match todo.kind {
                    TodoKind::Fixme => DiagnosticsSeverity::Fixme,
                    TodoKind::Warn => DiagnosticsSeverity::Warning,
                    TodoKind::Hack => DiagnosticsSeverity::Hack,
                    TodoKind::Note | TodoKind::Perf => DiagnosticsSeverity::Note,
                    TodoKind::Todo => DiagnosticsSeverity::Todo,
                };
                base_items.push(DiagnosticsItem {
                    id: format!("buf-todo-{idx}-{}-{}", todo.line, todo.col),
                    severity: sev,
                    file_label: active_title.clone(),
                    file_path: active_path.clone(),
                    line_1based: todo.line.saturating_add(1),
                    col_1based: todo.col.saturating_add(1),
                    message: format!("{}: {}", todo.kind.tag(), todo.text),
                });
            }
        }

        // 4. Active symbol references from Tinymist LSP
        references_popover.with_untracked(|rp| {
            for (idx, r) in rp.items.iter().take(80).enumerate() {
                base_items.push(DiagnosticsItem {
                    id: format!("ref-{idx}-{}-{}", r.line, r.col),
                    severity: DiagnosticsSeverity::Reference,
                    file_label: r.file_label.clone(),
                    file_path: r.filepath.clone(),
                    line_1based: r.line,
                    col_1based: r.col.saturating_add(1),
                    message: r.preview_line.clone(),
                });
            }
        });

        diagnostics_items.set(base_items.clone());

        // 5. Merge workspace-wide TODO annotations asynchronously without blocking the UI
        let ws_root = services.with(|s| s.workspace_root.clone());
        let active_path_skip = active_path;
        spawn(async move {
            let ws_todos = blocking(move || scan_workspace_todos(&ws_root, 180)).await;
            if let Ok(todos) = ws_todos {
                let mut merged = base_items;
                for (idx, todo) in todos.into_iter().enumerate() {
                    if active_path_skip.is_some() && todo.file_path == active_path_skip {
                        continue;
                    }
                    let sev = match todo.kind {
                        TodoKind::Fixme => DiagnosticsSeverity::Fixme,
                        TodoKind::Warn => DiagnosticsSeverity::Warning,
                        TodoKind::Hack => DiagnosticsSeverity::Hack,
                        TodoKind::Note | TodoKind::Perf => DiagnosticsSeverity::Note,
                        TodoKind::Todo => DiagnosticsSeverity::Todo,
                    };
                    let label = todo.rel_path.unwrap_or_else(|| "workspace".to_owned());
                    merged.push(DiagnosticsItem {
                        id: format!("ws-todo-{idx}-{}-{label}", todo.line),
                        severity: sev,
                        file_label: label,
                        file_path: todo.file_path,
                        line_1based: todo.line.saturating_add(1),
                        col_1based: todo.col.saturating_add(1),
                        message: format!("{}: {}", todo.kind.tag(), todo.text),
                    });
                }
                diagnostics_items.set(merged);
            }
        });
    };

    let surround_selection_with = move |delimiter: char, label: &'static str| {
        if let Some(api) = editor_ref.api::<EditorApi>() {
            let src = api.value();
            if let Some(sel) = api.selections().last() {
                let (a, b) = if sel.anchor <= sel.head {
                    (sel.anchor, sel.head)
                } else {
                    (sel.head, sel.anchor)
                };
                let mut start_b = utf16_pos_to_byte_offset(&src, a.line, a.column);
                let mut end_b = utf16_pos_to_byte_offset(&src, b.line, b.column);
                if start_b == end_b {
                    // Expand to word under caret when no explicit selection exists.
                    while start_b > 0 {
                        let Some(prev_ch) = src[..start_b].chars().next_back() else {
                            break;
                        };
                        if prev_ch.is_alphanumeric() || prev_ch == '_' {
                            start_b -= prev_ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    while end_b < src.len() {
                        let Some(next_ch) = src[end_b..].chars().next() else {
                            break;
                        };
                        if next_ch.is_alphanumeric() || next_ch == '_' {
                            end_b += next_ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                if let Some((updated, _)) = add_surround(&src, start_b..end_b, delimiter) {
                    apply_buffer_edit(updated, label);
                }
            }
        }
    };

    let run_inline_format =
        move |kind: InlineFormatKind, typst_status: &'static str, md_status: &'static str| {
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
                let is_md = is_markdown_language(active_lang.get_untracked().as_str());
                let (plan, status) = if is_md {
                    (toggle_markdown_inline(&src, &sels, kind), md_status)
                } else {
                    (toggle_inline_wrap(&src, &sels, kind), typst_status)
                };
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
            let decoded = match nsh_core::prelude::clipboard_image().await {
                Some(img) => match decode_clipboard_image_data_uri_typed(&img.url) {
                    Some(typed) => Some(typed),
                    None => blocking(read_clipboard_image_png)
                        .await
                        .ok()
                        .flatten()
                        .map(|bytes| DecodedClipboardImage {
                            bytes,
                            extension: "png",
                        }),
                },
                None => blocking(read_clipboard_image_png)
                    .await
                    .ok()
                    .flatten()
                    .map(|bytes| DecodedClipboardImage {
                        bytes,
                        extension: "png",
                    }),
            };
            let Some(image) = decoded else {
                toast_status.set(SharedString::from("No image found on clipboard"));
                return;
            };
            match save_clipboard_image_to_assets(
                &workspace_root,
                doc_path.as_deref().and_then(std::path::Path::parent),
                &on_paste_dir,
                &image.bytes,
                image.extension,
            ) {
                Ok((saved_path, rel)) => {
                    let is_md = is_markdown_language(active_lang.get_untracked().as_str());
                    let snippet = if is_md {
                        let rel_posix = rel.replace('\\', "/");
                        format!("![image]({rel_posix})")
                    } else {
                        format_typst_dropped_asset(&saved_path, &doc_dir, false)
                    };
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
                let (clamped_x, clamped_y) = clamp_editor_popover(x, y, 360.0, 300.0);
                code_actions_state.set(CodeActionsState {
                    open: true,
                    x: clamped_x,
                    y: clamped_y,
                    actions,
                    selected_index: 0,
                });
            }
        });
    };

    let trigger_typst_hover_at =
        move |line: u32, col: u32, x: f32, y: f32, line_h: f32, force_show: bool| {
            if active_lang.get_untracked().as_str() != "typst" {
                if force_show {
                    toast_status.set(SharedString::from(
                        "Interactive Typst hover is available in .typ documents",
                    ));
                }
                return;
            }
            if !force_show && !hover_periscope.get_untracked() {
                return;
            }
            let src = buffer_text.get_untracked();
            let byte_off = utf16_pos_to_byte_offset(&src, line, col);
            if !force_show && !is_typst_hover_command_target(&src, byte_off) {
                schedule_hover_dismiss(hover_card, 260);
                return;
            }
            // Tinymist Typst package hover (`@preview/pkg:ver`, `@local/pkg:ver`):
            // shows Called vs Latest version, package description, metadata, links, one-click
            // Upgrade button, and clickable Available Versions chips in <1ms offline!
            if let Some(pkg_info) = inspect_package_spec_at_cursor(&src, byte_off) {
                if !universe_sync_started.get_untracked() {
                    universe_sync_started.set(true);
                    let gate = services.with(|s| s.net_gate.clone());
                    spawn(async move {
                        let _ = blocking(move || sync_typst_universe_index_online(&gate)).await;
                    });
                }
                let pkg_symbol = format!("@{}/{}", pkg_info.namespace, pkg_info.name);
                let md = format_package_hover_markdown(&pkg_info);
                hover_card.update(|h| {
                    h.open_for_symbol(
                        x,
                        y,
                        line_h,
                        pkg_symbol.clone(),
                        "Package".to_owned(),
                        LspHoverInfo {
                            contents: md.clone(),
                            markdown: md,
                            periscope_svg_uri: None,
                            range_start_line: Some(line),
                            range_end_line: Some(line),
                        },
                        None,
                        Some(pkg_info),
                        line,
                        col,
                    );
                });
                if force_show {
                    toast_status.set(SharedString::from(format!("Package: {pkg_symbol}")));
                }
                return;
            }
            let color_swatch = find_color_match_at_byte(&src, byte_off).map(|m| {
                (
                    f32::from(m.rgba.r) / 255.0,
                    f32::from(m.rgba.g) / 255.0,
                    f32::from(m.rgba.b) / 255.0,
                    f32::from(m.rgba.a) / 255.0,
                )
            });
            let word = extract_word_around_byte(&src, byte_off);
            let reflected_doc = if word.is_empty() {
                None
            } else {
                lookup_typst_doc_target(&word)
            };
            let doc_entry = if word.is_empty() {
                None
            } else {
                lookup_typst_doc(&word)
            };
            let tidy_md = if word.is_empty() {
                None
            } else {
                extract_tidy_doc_comment(&src, &word)
            };
            let symbol_kind = doc_entry.map_or_else(
                || {
                    if tidy_md.is_some() || reflected_doc.is_some() {
                        "Function".to_owned()
                    } else if word.starts_with('@') {
                        "Reference".to_owned()
                    } else if word.starts_with('<') {
                        "Label".to_owned()
                    } else {
                        "Typst".to_owned()
                    }
                },
                |d| d.kind.to_owned(),
            );
            let symbol_name = if tidy_md.is_some() {
                word.clone()
            } else if let Some((ref reflected_title, _)) = reflected_doc {
                reflected_title.clone()
            } else {
                doc_entry
                    .map(|d| d.name.to_owned())
                    .unwrap_or_else(|| word.clone())
            };

            // Instant zero-latency offline hover: prefer user tidy `///` comments, then live
            // Typst 0.15.1 reflection (`lookup_typst_doc_target`), then static catalog fallback
            // so hovering `page`, `text`, `table`, `figure`, `heading`, etc. shows full
            // Tinymist-grade docs in <1ms before async LSP/AST queries return!
            let instant_info: Option<LspHoverInfo> = if let Some(md) = &tidy_md {
                Some(LspHoverInfo {
                    contents: md.clone(),
                    markdown: md.clone(),
                    periscope_svg_uri: None,
                    range_start_line: Some(line),
                    range_end_line: Some(line),
                })
            } else if let Some((_, ref md)) = reflected_doc {
                Some(LspHoverInfo {
                    contents: md.clone(),
                    markdown: md.clone(),
                    periscope_svg_uri: None,
                    range_start_line: Some(line),
                    range_end_line: Some(line),
                })
            } else {
                doc_entry.map(|doc| {
                    let md = build_rich_typst_hover_markdown(doc, None);
                    LspHoverInfo {
                        contents: format!("{}\n\n{}", doc.signature, doc.summary),
                        markdown: md,
                        periscope_svg_uri: None,
                        range_start_line: Some(line),
                        range_end_line: Some(line),
                    }
                })
            };

            let mut request_seq = 0_u64;
            let had_instant = if let Some(info) = instant_info {
                hover_card.update(|h| {
                    request_seq = h.open_for_symbol(
                        x,
                        y,
                        line_h,
                        symbol_name.clone(),
                        symbol_kind.clone(),
                        info,
                        color_swatch,
                        None,
                        line,
                        col,
                    );
                });
                if force_show {
                    let label = if symbol_name.is_empty() {
                        "Typst Hover".to_owned()
                    } else {
                        format!("Hover: {symbol_name}")
                    };
                    toast_status.set(SharedString::from(label));
                }
                true
            } else {
                hover_card.update(|h| {
                    h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
                    request_seq = h.dismiss_seq;
                });
                false
            };

            let lsp_opt = services.with(|s| s.tinymist_lsp_handle());
            let inproc_opt = active_tab_id
                .get_untracked()
                .and_then(|tid| services.with(|s| s.get_in_process_typst_for_tab(tid.0)));
            if lsp_opt.is_none() && inproc_opt.is_none() {
                if force_show && !had_instant {
                    toast_status.set(SharedString::from("No Typst hover documentation at cursor"));
                }
                return;
            }
            spawn(async move {
                let resolved = blocking(move || {
                    if let Some((lsp, uri)) = lsp_opt
                        && let Some(mut lsp_info) =
                            ShellServices::query_lsp_hover_rich(&lsp, &uri, &src, line, col)
                    {
                        if let Some(doc) = doc_entry
                            && !lsp_info.markdown.contains("**Example**")
                            && !lsp_info.markdown.contains("```typst")
                        {
                            let eval_opt = lsp_info.contents.trim();
                            let enriched = build_rich_typst_hover_markdown(
                                doc,
                                (!eval_opt.is_empty()).then_some(eval_opt),
                            );
                            lsp_info.markdown = enriched;
                        }
                        return Some(lsp_info);
                    }
                    if let Some(sess) = inproc_opt
                        && let Some(ide_tip) = sess.ide_hover_tooltip(line, col)
                    {
                        return Some(ide_tip);
                    }
                    None
                })
                .await
                .ok()
                .flatten();

                if let Some(info) = resolved {
                    if hover_card.with_untracked(|h| {
                        h.dismiss_seq == request_seq && h.history_back.is_empty()
                    }) {
                        hover_card.update(|h| {
                            h.open = true;
                            h.dismiss_seq = request_seq;
                            h.x = x;
                            h.y = y;
                            h.anchor_line_height = line_h.max(16.0);
                            h.symbol_name = symbol_name;
                            h.symbol_kind = symbol_kind;
                            h.info = info;
                            h.color_swatch = color_swatch;
                            h.package_info = None;
                            h.source_line = line;
                            h.source_col = col;
                        });
                        if force_show && !had_instant {
                            toast_status.set(SharedString::from("Hover ready"));
                        }
                    }
                } else if force_show && !had_instant {
                    toast_status.set(SharedString::from("No Typst hover documentation at cursor"));
                }
            });
        };

    // --- Power Feature Helpers (Sticky Scroll, Minimap, Inline/Split Diff, Local History
    // Timeline, Universal Color Swatches Palette, Editable Multibuffer, Peek Definition & Tasks) ---
    // Pre-index all sticky-scroll scope intervals once per `(analysis_text, active_lang)` edit
    // so 120 Hz scroll updates resolve active headers via binary search in microseconds.
    let sticky_scope_index_memo = computed(move || {
        if !sticky_scroll_enabled.get() {
            return StickyScopeIndex::default();
        }
        let lang = active_lang.get();
        analysis_text.with(|src| StickyScopeIndex::build(src, lang.as_str()))
    });

    let sticky_scopes_memo = computed(move || {
        if !sticky_scroll_enabled.get() {
            return Vec::new();
        }
        let top = editor_top_line.get();
        sticky_scope_index_memo.with(|index| index.scopes_at(top, 4))
    });

    // Memoize the O(N) downsampled document silhouette + Overview Ruler markers separately from
    // scroll/caret lines so the static 360-bar minimap canvas performs ZERO redraws on scroll or
    // zoom, while the lightweight 6-rect viewport lens canvas updates with zero `Vec` cloning.
    let minimap_content_memo = computed(move || {
        if !minimap_enabled.get() {
            return MinimapSnapshot::default();
        }
        let mut marks = Vec::new();
        active_git_hunks.with(|hunks| {
            for h in hunks {
                let kind = match h.kind {
                    HunkKind::Added => OverviewMarkKind::GitAdded,
                    HunkKind::Modified => OverviewMarkKind::GitModified,
                    HunkKind::Deleted => OverviewMarkKind::GitDeleted,
                };
                marks.push(OverviewMark {
                    line_0: h.after_start,
                    kind,
                });
            }
        });
        diagnostics_items.with(|items| {
            let active_title =
                wb.with_untracked(|w| w.active_tab().map_or_else(String::new, |t| t.title.clone()));
            for item in items.iter().take(200) {
                if item.file_label == active_title || item.file_path.is_none() {
                    let kind = match item.severity {
                        DiagnosticsSeverity::Error => OverviewMarkKind::DiagnosticError,
                        DiagnosticsSeverity::Warning => OverviewMarkKind::DiagnosticWarn,
                        DiagnosticsSeverity::Todo
                        | DiagnosticsSeverity::Fixme
                        | DiagnosticsSeverity::Note
                        | DiagnosticsSeverity::Hack => OverviewMarkKind::TodoItem,
                        DiagnosticsSeverity::Reference => OverviewMarkKind::SearchMatch,
                    };
                    marks.push(OverviewMark {
                        line_0: item.line_1based.saturating_sub(1),
                        kind,
                    });
                }
            }
        });
        analysis_text.with(|src| MinimapSnapshot::build(src, 0, 0, 1, marks))
    });

    let minimap_viewport_memo = computed(move || {
        if !minimap_enabled.get() {
            return MinimapViewport::default();
        }
        let total_lines = minimap_content_memo.with(|base| base.total_lines);
        let active_line = current_cursor_line.get().saturating_sub(1) as usize;
        let viewport_start_line = editor_top_line.get() as usize;
        let line_h = (editor_font_size.get() * 1.54).max(10.0);
        let viewport_visible_lines = ((editor_viewport_h.get() / line_h).ceil() as usize).max(1);
        MinimapViewport {
            total_lines,
            active_line,
            viewport_start_line,
            viewport_visible_lines,
        }
    });

    // Layered decoration memos: separate document-edit parsing from line/column cursor movement
    // and defer font-size-dependent decorations to `editor_decoration_font_pt` so active zoom
    // gestures and typing never re-parse math conceals, rainbow brackets, colors, or TODOs.
    let math_conceal_all_spans_memo = computed(move || {
        let big_file = big_file_status.with(|b| b.is_big_file);
        if big_file || !math_conceal_enabled.get() || active_lang.get().as_str() != "typst" {
            return Vec::new();
        }
        let mode_str = math_conceal_mode.get();
        analysis_text.with(|src| {
            if src.len() > 250_000 {
                return Vec::new();
            }
            let mode = match mode_str.trim().to_ascii_lowercase().as_str() {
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
            compute_math_conceals(src, &cfg)
        })
    });

    let color_swatch_matches_memo = computed(move || {
        let big_file = big_file_status.with(|b| b.is_big_file);
        if big_file || !color_swatches_enabled.get() {
            return Vec::new();
        }
        analysis_text.with(|src| extract_universal_colors(src))
    });

    let color_swatch_decs_memo = computed(move || {
        let font_pt = editor_decoration_font_pt.get();
        color_swatch_matches_memo
            .with(|matches| build_color_swatch_decorations_from_matches(matches, font_pt))
    });

    let rainbow_bracket_cache_memo = computed(move || {
        let big_file = big_file_status.with(|b| b.is_big_file);
        let is_dark_now = dark_mode.get();
        if big_file || !rainbow_brackets_enabled.get() {
            return RainbowBracketCache::default();
        }
        analysis_text.with(|src| RainbowBracketCache::build(src, is_dark_now))
    });

    let static_doc_decs_memo = computed(move || {
        let lang = active_lang.get();
        let big_file = big_file_status.with(|b| b.is_big_file);
        let comments = active_review_comments.get();
        let sem_tokens = lsp_semantic_tokens.get();
        let hunks = active_git_hunks.get();
        let _style_rev = style_token_rev.get();
        analysis_text.with(|src| {
            let mut decs = build_static_document_decorations(
                src,
                lang.as_str(),
                big_file,
                &comments,
                &sem_tokens,
                &hunks,
            );
            if !big_file {
                let spans = services.with(|s| {
                    if s.style_tokens.active_slot_count() == 0 {
                        Vec::new()
                    } else {
                        s.style_tokens.find_all_ranges(src)
                    }
                });
                for sp in spans.into_iter().take(400) {
                    let mut dec = EditorDecoration::default();
                    dec.range = EditorRange::new(
                        byte_offset_to_utf16_pos(src, sp.start),
                        byte_offset_to_utf16_pos(src, sp.end),
                    );
                    let cls = match sp.slot {
                        StyleSlot::One => "bg-cyan-500/30 rounded-sm",
                        StyleSlot::Two => "bg-amber-500/30 rounded-sm",
                        StyleSlot::Three => "bg-rose-500/30 rounded-sm",
                        StyleSlot::Four => "bg-purple-500/30 rounded-sm",
                        StyleSlot::Five => "bg-emerald-500/30 rounded-sm",
                    };
                    dec.class = Some(SharedString::from(cls));
                    decs.push(dec);
                }
            }
            decs
        })
    });

    let line_scoped_decs_memo = computed(move || {
        let lang = active_lang.get();
        let big_file = big_file_status.with(|b| b.is_big_file);
        let caret_lines = active_caret_lines.get();
        let hints = lsp_inlay_hints.get();
        let focus_dim = focus_dim_enabled.get();
        let cursor_line0 = current_cursor_line.get().saturating_sub(1);
        let font_pt = editor_decoration_font_pt.get();
        let ui_font_scale = nsh_core::prelude::font_scale().max(0.25);
        let is_dark_now = dark_mode.get();
        math_conceal_all_spans_memo.with(|all_spans| {
            analysis_text.with(|src| {
                build_line_scoped_decorations(
                    src,
                    lang.as_str(),
                    big_file,
                    all_spans,
                    &caret_lines,
                    &hints,
                    focus_dim,
                    cursor_line0,
                    font_pt,
                    ui_font_scale,
                    is_dark_now,
                )
            })
        })
    });

    let resolve_active_file_info = move || -> (Option<PathBuf>, String, String) {
        wb.with_untracked(|w| {
            let Some(t) = w.active_tab() else {
                return (None, "buffer".to_owned(), "untitled".to_owned());
            };
            match &t.kind {
                TabKind::File { path: Some(p) } => {
                    (Some(PathBuf::from(p)), t.title.clone(), p.clone())
                }
                _ => (None, t.title.clone(), format!("buffer:{}", t.title)),
            }
        })
    };

    let open_or_refresh_inline_diff = move |open_now: bool| {
        let (path_opt, label, _key) = resolve_active_file_info();
        let current = buffer_text.get_untracked();
        let ws_root = services.with(|s| s.workspace_root.clone());
        let (base_opt, has_git_head) = if let Some(ref path) = path_opt {
            if let Some(head) = head_file_content(&ws_root, path) {
                (Some(head), true)
            } else {
                (std::fs::read_to_string(path).ok(), false)
            }
        } else {
            (None, false)
        };
        let Some(base) = base_opt else {
            toast_status.set(SharedString::from(
                "Inline diff requires a Git-tracked or saved disk file",
            ));
            inline_diff_peek.update(|d| d.open = false);
            return;
        };
        let hunks = compute_detailed_diff_hunks(&base, &current);
        if hunks.is_empty() {
            inline_diff_peek.set(InlineDiffPeekState {
                open: false,
                active_hunk_idx: 0,
                hunks: Vec::new(),
                file_label: label,
                has_git_head,
            });
            if open_now {
                toast_status.set(SharedString::from("No local modifications to diff"));
            }
            return;
        }
        let line0 = current_cursor_line.get_untracked().saturating_sub(1);
        let active_idx = find_hunk_at_line(&hunks, line0).unwrap_or(0);
        inline_diff_peek.set(InlineDiffPeekState {
            open: true,
            active_hunk_idx: active_idx,
            hunks,
            file_label: label,
            has_git_head,
        });
    };

    let open_split_diff_for =
        move |source: SplitDiffSource, custom_left: Option<(String, String)>| {
            let (path_opt, label, _key) = resolve_active_file_info();
            let right_text = buffer_text.get_untracked();
            let ws_root = services.with(|s| s.workspace_root.clone());
            let active_tid = active_tab_id.get_untracked();
            let other_tabs: Vec<(u64, String)> = wb.with_untracked(|w| {
                w.tabs
                    .iter()
                    .filter(|t| Some(t.id) != active_tid)
                    .map(|t| (t.id.0, t.title.clone()))
                    .collect()
            });
            let selected_other = split_diff_modal
                .with_untracked(|s| s.selected_other_tab)
                .filter(|id| other_tabs.iter().any(|(tid, _)| tid == id))
                .or_else(|| other_tabs.first().map(|(tid, _)| *tid));

            if let Some((left_title, left_text)) = custom_left {
                let doc = compute_split_diff(
                    left_title,
                    &left_text,
                    format!("{label} (Current)"),
                    &right_text,
                );
                split_diff_modal.set(SplitDiffModalState {
                    open: true,
                    source,
                    other_tab_options: other_tabs,
                    selected_other_tab: selected_other,
                    active_hunk: 0,
                    doc,
                });
                return;
            }

            match source {
                SplitDiffSource::Clipboard => {
                    let right_label = format!("{label} (Current)");
                    spawn(async move {
                        let clip = nsh_core::prelude::clipboard_text().await;
                        let doc = compute_split_diff("Clipboard", &clip, right_label, &right_text);
                        split_diff_modal.set(SplitDiffModalState {
                            open: true,
                            source: SplitDiffSource::Clipboard,
                            other_tab_options: other_tabs,
                            selected_other_tab: selected_other,
                            active_hunk: 0,
                            doc,
                        });
                    });
                }
                SplitDiffSource::GitHead => {
                    let left_text = path_opt
                        .as_deref()
                        .and_then(|p| head_file_content(&ws_root, p))
                        .or_else(|| {
                            path_opt
                                .as_deref()
                                .and_then(|p| std::fs::read_to_string(p).ok())
                        })
                        .unwrap_or_default();
                    let doc = compute_split_diff(
                        format!("{label} (Git HEAD)"),
                        &left_text,
                        format!("{label} (Working)"),
                        &right_text,
                    );
                    split_diff_modal.set(SplitDiffModalState {
                        open: true,
                        source,
                        other_tab_options: other_tabs,
                        selected_other_tab: selected_other,
                        active_hunk: 0,
                        doc,
                    });
                }
                SplitDiffSource::SavedDisk => {
                    let left_text = path_opt
                        .as_deref()
                        .and_then(|p| std::fs::read_to_string(p).ok())
                        .unwrap_or_else(|| right_text.clone());
                    let doc = compute_split_diff(
                        format!("{label} (Saved on Disk)"),
                        &left_text,
                        format!("{label} (Live Buffer)"),
                        &right_text,
                    );
                    split_diff_modal.set(SplitDiffModalState {
                        open: true,
                        source,
                        other_tab_options: other_tabs,
                        selected_other_tab: selected_other,
                        active_hunk: 0,
                        doc,
                    });
                }
                SplitDiffSource::OtherTab => {
                    let (left_title, left_text) = selected_other
                        .and_then(|target_id| {
                            wb.with_untracked(|w| {
                                w.tabs
                                    .iter()
                                    .find(|t| t.id.0 == target_id)
                                    .map(|t| (t.title.clone(), t.content.clone()))
                            })
                        })
                        .unwrap_or_else(|| ("(No other open tab)".to_owned(), String::new()));
                    let doc = compute_split_diff(
                        left_title,
                        &left_text,
                        format!("{label} (Active)"),
                        &right_text,
                    );
                    split_diff_modal.set(SplitDiffModalState {
                        open: true,
                        source,
                        other_tab_options: other_tabs,
                        selected_other_tab: selected_other,
                        active_hunk: 0,
                        doc,
                    });
                }
            }
        };

    let load_timeline_entry_content =
        move |entry: &local_history::TimelineEntry, file_key: &str| -> Option<String> {
            let ws_root = services.with(|s| s.workspace_root.clone());
            match entry.source {
                TimelineSource::LocalSave => {
                    let sid = entry.snapshot_id?;
                    let store = LocalHistoryStore::new(&ws_root);
                    store.get_snapshot(file_key, sid).map(|s| s.content)
                }
                TimelineSource::GitCommit => {
                    let hash = entry.commit_hash.as_deref()?;
                    let path = PathBuf::from(file_key);
                    load_git_file_at_commit(&ws_root, &path, hash)
                }
            }
        };

    let open_file_timeline = move || {
        let (path_opt, label, file_key) = resolve_active_file_info();
        let ws_root = services.with(|s| s.workspace_root.clone());
        let store = LocalHistoryStore::new(&ws_root);
        let local = store.list_snapshots(&file_key);
        let git_commits = path_opt
            .as_deref()
            .map(|p| load_git_file_commits(&ws_root, p, 30))
            .unwrap_or_default();
        let entries = build_unified_timeline(&local, &git_commits);
        let preview_excerpt = entries
            .first()
            .and_then(|e| load_timeline_entry_content(e, &file_key))
            .unwrap_or_else(|| {
                "No Local History snapshots or Git commits yet. Save the file or click 'Save Checkpoint'.".to_owned()
            });
        timeline_modal.set(TimelineModalState {
            open: true,
            file_label: label,
            file_key,
            entries,
            selected_idx: 0,
            preview_excerpt,
            filter_source: None,
        });
    };

    let open_project_color_palette = move || {
        let ws_root = services.with(|s| s.workspace_root.clone());
        let (_, active_label, _) = resolve_active_file_info();
        let active_src = buffer_text.get_untracked();
        let mut files: Vec<(String, String)> = vec![(active_label.clone(), active_src)];
        let indexed = index_workspace_files(&ws_root, 120);
        let mut scanned_count = 1_usize;
        for entry in indexed.into_iter().take(80) {
            if entry.rel_path == active_label {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(&entry.abs_path)
                && content.len() <= 256 * 1024
            {
                files.push((entry.rel_path, content));
                scanned_count += 1;
            }
        }
        let entries = scan_project_palette(&files, 240);
        project_palette_modal.set(ProjectPaletteModalState {
            open: true,
            entries,
            filter: String::new(),
            total_files_scanned: scanned_count,
        });
    };

    let open_multibuffer = move |source: MultibufferSource| {
        let ws_root = services.with(|s| s.workspace_root.clone());
        let mut excerpts = Vec::new();
        let mut next_id = 0_usize;
        let query = replace_find_pattern.get_untracked();

        match source {
            MultibufferSource::WorkspaceSearch => {
                let effective_q = if query.trim().is_empty() {
                    let sel = editor_ref
                        .api::<EditorApi>()
                        .map(|a| a.selected_text())
                        .unwrap_or_default();
                    if sel.trim().is_empty() || sel.contains('\n') {
                        "fn ".to_owned()
                    } else {
                        sel.trim().to_owned()
                    }
                } else {
                    query.clone()
                };
                let hits = live_grep_workspace(&ws_root, &effective_q, 24);
                for hit in hits {
                    if let Ok(full) = std::fs::read_to_string(&hit.abs_path) {
                        let line0 = hit.line_number.saturating_sub(1) as u32;
                        let (s0, e0, text) = extract_excerpt_lines(&full, line0, 2);
                        excerpts.push(MultibufferExcerpt {
                            id: next_id,
                            file_path: hit.abs_path,
                            display_path: hit.rel_path,
                            start_line_0: s0,
                            end_line_0: e0,
                            header_badge: format!("Match L{}", hit.line_number),
                            original_text: text.clone(),
                            edited_text: text,
                        });
                        next_id += 1;
                    }
                }
            }
            MultibufferSource::GitModified => {
                let changed = git_summary.with_untracked(|g| g.file_badges.clone());
                for (rel, badge) in changed.into_iter().take(20) {
                    let abs = ws_root.join(&rel);
                    if let Ok(full) = std::fs::read_to_string(&abs) {
                        let head = head_file_content(&ws_root, &abs).unwrap_or_default();
                        let hunks = compute_detailed_diff_hunks(&head, &full);
                        let center = hunks
                            .first()
                            .map_or(0, |h| h.new_start_1based.saturating_sub(1));
                        let (s0, e0, text) = extract_excerpt_lines(&full, center, 4);
                        excerpts.push(MultibufferExcerpt {
                            id: next_id,
                            file_path: abs,
                            display_path: rel.to_string_lossy().into_owned(),
                            start_line_0: s0,
                            end_line_0: e0,
                            header_badge: format!("Git {badge:?}"),
                            original_text: text.clone(),
                            edited_text: text,
                        });
                        next_id += 1;
                    }
                }
            }
            MultibufferSource::DiagnosticsAndTodos => {
                refresh_diagnostics_items();
                let items = diagnostics_items.get_untracked();
                for item in items.into_iter().take(24) {
                    let abs = item
                        .file_path
                        .clone()
                        .or_else(|| resolve_active_file_info().0);
                    if let Some(path) = abs
                        && let Ok(full) = std::fs::read_to_string(&path)
                    {
                        let line0 = item.line_1based.saturating_sub(1);
                        let (s0, e0, text) = extract_excerpt_lines(&full, line0, 2);
                        excerpts.push(MultibufferExcerpt {
                            id: next_id,
                            file_path: path,
                            display_path: item.file_label,
                            start_line_0: s0,
                            end_line_0: e0,
                            header_badge: item.severity.badge().to_owned(),
                            original_text: text.clone(),
                            edited_text: text,
                        });
                        next_id += 1;
                    }
                }
            }
        }

        // Always fall back to the active disk-backed file if no external hits exist so the user can still inspect/edit immediately.
        if excerpts.is_empty()
            && let (Some(abs), label, _) = resolve_active_file_info()
        {
            let full = buffer_text.get_untracked();
            let line0 = current_cursor_line.get_untracked().saturating_sub(1);
            let (s0, e0, text) = extract_excerpt_lines(&full, line0, 5);
            excerpts.push(MultibufferExcerpt {
                id: 0,
                file_path: abs,
                display_path: label,
                start_line_0: s0,
                end_line_0: e0,
                header_badge: "Active Buffer".to_owned(),
                original_text: text.clone(),
                edited_text: text,
            });
        }

        multibuffer_modal.set(MultibufferModalState {
            open: true,
            source,
            title: format!("Editable Multibuffer: {}", source.label()),
            query,
            excerpts,
        });
    };

    let open_peek_definition = move || {
        let (path_opt, label, _) = resolve_active_file_info();
        let src = buffer_text.get_untracked();
        let line0 = current_cursor_line.get_untracked().saturating_sub(1);
        let col0 = current_cursor_col.get_untracked();
        let sel = editor_ref
            .api::<EditorApi>()
            .map(|a| a.selected_text())
            .unwrap_or_default();
        let symbol = if !sel.trim().is_empty() && !sel.contains('\n') && sel.trim().len() <= 64 {
            sel.trim().trim_start_matches(['#', '@']).to_owned()
        } else {
            extract_symbol_at_cursor(&src, line0, col0).unwrap_or_default()
        };
        if symbol.is_empty() {
            toast_status.set(SharedString::from(
                "Place cursor on a symbol to Peek Definition",
            ));
            return;
        }
        let ws_root = services.with(|s| s.workspace_root.clone());
        let mut ws_files = Vec::new();
        for entry in index_workspace_files(&ws_root, 120).into_iter().take(80) {
            if path_opt.as_deref() == Some(entry.abs_path.as_path()) {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(&entry.abs_path)
                && content.len() <= 256 * 1024
            {
                ws_files.push((entry.abs_path, entry.rel_path, content));
            }
        }
        let locations =
            resolve_symbol_definitions(&symbol, path_opt.as_deref(), &label, &src, &ws_files, 16);
        if locations.is_empty() {
            toast_status.set(SharedString::from(format!(
                "No definition found for `{symbol}`"
            )));
            return;
        }
        peek_definition_state.set(PeekDefinitionState {
            open: true,
            symbol,
            locations,
            selected_idx: 0,
        });
    };

    let open_tasks_runner = move || {
        let ws_root = services.with(|s| s.workspace_root.clone());
        let (path_opt, _, _) = resolve_active_file_info();
        let src = buffer_text.get_untracked();
        let line0 = current_cursor_line.get_untracked().saturating_sub(1);
        let tasks = discover_workspace_tasks(&ws_root, path_opt.as_deref(), &src, line0);
        tasks_modal.set(TasksModalState {
            open: true,
            query: String::new(),
            tasks,
            selected_idx: 0,
            last_run_label: tasks_modal.with_untracked(|t| t.last_run_label.clone()),
        });
    };

    let execute_workspace_task = move |task: WorkspaceTask| {
        let ws_root = services.with(|s| s.workspace_root.clone());
        let cwd = task.cwd.clone().unwrap_or(ws_root);
        let cmd_str = task.command.clone();
        let label = task.label.clone();
        tasks_modal.update(|t| {
            t.open = false;
            t.last_run_label = Some(label.clone());
        });
        terminal_open.set(true);
        services.with_mut(|mut s| {
            let banner = format!("\r\n$ {cmd_str}\r\n");
            s.terminal.feed_bytes(banner.as_bytes());
        });
        terminal_rev.update(|r| *r = r.wrapping_add(1));
        toast_status.set(SharedString::from(format!("Running task: {label}...")));
        spawn(async move {
            let res = blocking(move || {
                #[cfg(windows)]
                let mut c = {
                    let mut p = std::process::Command::new("powershell");
                    p.args(["-NoProfile", "-Command", &cmd_str]);
                    p
                };
                #[cfg(not(windows))]
                let mut c = {
                    let mut p = std::process::Command::new("sh");
                    p.args(["-c", &cmd_str]);
                    p
                };
                c.current_dir(&cwd).output()
            })
            .await;
            let mut out_text = String::new();
            let status_msg = match res {
                Ok(Ok(out)) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    if !stdout.is_empty() {
                        out_text.push_str(&stdout.replace('\n', "\r\n"));
                    }
                    if !stderr.is_empty() {
                        out_text.push_str(&stderr.replace('\n', "\r\n"));
                    }
                    let code = out.status.code().unwrap_or(-1);
                    out_text.push_str(&format!("\r\n[exit {code}]\r\n"));
                    format!("Task `{label}` finished (exit {code})")
                }
                Ok(Err(err)) => {
                    out_text.push_str(&format!("Task spawn failed: {err}\r\n"));
                    format!("Task `{label}` failed: {err}")
                }
                Err(err) => {
                    out_text.push_str(&format!("Task cancelled: {err}\r\n"));
                    format!("Task `{label}` cancelled")
                }
            };
            services.with_mut(|mut s| {
                s.terminal.feed_bytes(out_text.as_bytes());
            });
            terminal_rev.update(|r| *r = r.wrapping_add(1));
            toast_status.set(SharedString::from(status_msg));
        });
    };

    let is_symbols_panel_zoom_target = move || {
        if active_panel.get_untracked() != Some(SidePanel::TypstStudio)
            || typst_studio_tab.get_untracked() != TypstStudioTab::Symbols
        {
            return false;
        }
        let any_modal = settings_open.get_untracked()
            || settings_fallback_open.get_untracked()
            || quick_open.get_untracked()
            || go_to_line_open.get_untracked()
            || datetime_modal_open.get_untracked()
            || summary_open.get_untracked()
            || ws_dialog_state.get_untracked() != WorkspaceDialogState::Closed
            || ws_popover_open.get_untracked()
            || tab_list_open.get_untracked()
            || break_mode.get_untracked()
            || fuzzy_picker.with_untracked(|f| f.open)
            || workspace_replace.with_untracked(|g| g.open)
            || context_menu.with_untracked(|m| m.open)
            || typst_assist.with_untracked(|a| a.open)
            || export_modal.with_untracked(|m| m.open)
            || matrix_modal.with_untracked(|m| m.open)
            || code_actions_state.with_untracked(|c| c.open)
            || comment_composer.with_untracked(|c| c.open)
            || rename_symbol_modal.with_untracked(|r| r.open)
            || references_popover.with_untracked(|r| r.open)
            || color_picker_state.with_untracked(|c| c.open)
            || presentation_state.with_untracked(|p| p.open)
            || split_diff_modal.with_untracked(|s| s.open)
            || timeline_modal.with_untracked(|t| t.open)
            || project_palette_modal.with_untracked(|p| p.open)
            || multibuffer_modal.with_untracked(|m| m.open)
            || peek_definition_state.with_untracked(|p| p.open)
            || tasks_modal.with_untracked(|t| t.open)
            || spell_quick_fix.with_untracked(|s| s.open);
        !any_modal
            && (typst_symbols_hovered.get_untracked() || typst_symbols_focused.get_untracked())
    };

    let services_dispatch = services;
    let cx_dispatch = panel_cx;
    let dispatch = move |cmd: CommandId| match cmd {
        CommandId::ToggleQuickCommands => {
            quick_query.set(String::new());
            quick_open.update(|v| *v = !*v);
        }
        CommandId::ToggleTabList => {
            close_ws_dialogs();
            tab_list_open.update(|v| *v = !*v);
        }
        CommandId::ToggleSidePanel => {
            trigger_panel_resize_animation(resolve_motion_mode());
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
        CommandId::CycleSidebarIconStyle => {
            let next_idx = (rail_icon_pack.get_untracked().index() + 1) % RailIconPack::COUNT;
            let next_pack = RailIconPack::ALL[next_idx];
            rail_icon_pack.set(next_pack);
            services_dispatch.with_mut(|mut s| s.save_rail_icon_pack(next_pack));
            toast_status.set(SharedString::from(format!(
                "Sidebar Icons: {}",
                next_pack.label()
            )));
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
        CommandId::ToggleScreenCaptureProtection => {
            let next = !prevent_screen_capture.get_untracked();
            prevent_screen_capture.set(next);
            services_dispatch.with_mut(|mut s| s.save_prevent_screen_capture(next));
            let report = apply_os_privacy_shield(next);
            toast_status.set(SharedString::from(privacy_shield_toast_message(report)));
        }
        CommandId::ToggleStartPage => {
            home_open.update(|h| *h = !*h);
        }
        CommandId::ToggleTerminalDrawer => {
            trigger_panel_resize_animation(resolve_motion_mode());
            terminal_open.update(|t| *t = !*t);
        }
        CommandId::CycleInputProfile => {
            let next = match input_profile.get_untracked() {
                InputProfile::Standard => InputProfile::Modal,
                InputProfile::Modal => InputProfile::Hybrid,
                InputProfile::Hybrid => InputProfile::Standard,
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
                            if local_history_enabled.get_untracked() {
                                let ws_root = services.with(|s| s.workspace_root.clone());
                                let store = LocalHistoryStore::new(&ws_root);
                                let _ = store.record_snapshot(&path, "File saved", &content);
                            }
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
                if let Ok(paths) = file_dialog().open_files().await {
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
                if let Ok(Some(dir)) = file_dialog().open_folder().await {
                    open_folder_in_sidebar(dir);
                }
            });
        }
        CommandId::OpenScratchHomeFolder => {
            let dir = services.with(|s| s.scratch_home_dir.clone());
            let _ = std::fs::create_dir_all(&dir);
            open_folder_in_sidebar(dir);
            active_panel.set(Some(SidePanel::Explorer));
        }
        CommandId::ChooseScratchHomeFolder => {
            let current_dir = services.with(|s| s.scratch_home_dir.clone());
            toast_status.set(SharedString::from("Select Scratch / Home directory..."));
            spawn(async move {
                if let Ok(Some(chosen)) = file_dialog()
                    .title("Select Scratch / Home Directory")
                    .directory(current_dir)
                    .open_folder()
                    .await
                {
                    let res = services.with_mut(|mut s| s.set_scratch_home_dir(chosen));
                    match res {
                        Ok(applied) => {
                            scratch_home_dir.set(applied.display().to_string());
                            notes_revision.update(|v| *v += 1);
                            toast_status.set(SharedString::from(format!(
                                "Scratch / Home directory set: {}",
                                applied.display()
                            )));
                        }
                        Err(err) => {
                            toast_status.set(SharedString::from(err));
                        }
                    }
                }
            });
        }
        CommandId::NewScratchFile => {
            let dir = services.with(|s| s.scratch_home_dir.clone());
            if let Err(err) = std::fs::create_dir_all(&dir) {
                toast_status.set(SharedString::from(format!(
                    "Failed to create scratch folder: {err}"
                )));
            } else {
                let stamp = chrono::Local::now().format("%Y-%m-%d").to_string();
                let mut chosen_path = dir.join(format!("scratch-{stamp}.md"));
                let mut idx = 1_u32;
                while chosen_path.exists() && idx < 999 {
                    idx += 1;
                    chosen_path = dir.join(format!("scratch-{stamp}-{idx:02}.md"));
                }
                let title = chosen_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("scratch.md")
                    .to_owned();
                let body = format!("# Scratch ({stamp})\n\n");
                if let Err(err) = std::fs::write(&chosen_path, &body) {
                    toast_status.set(SharedString::from(format!(
                        "Failed to create scratch file: {err}"
                    )));
                } else {
                    workspace_root_rev.update(|v| *v += 1);
                    let _ = open_local_path(chosen_path);
                    toast_status.set(SharedString::from(format!(
                        "Created {title} in Scratch / Home folder"
                    )));
                }
            }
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
                    TabVisualStyle::Pill => TabVisualStyle::Attached,
                    TabVisualStyle::Attached => TabVisualStyle::Pill,
                };
            });
        }
        CommandId::NewBufferNote => {
            home_open.set(false);
            hex_mode.set(false);
            let n = wb.with(|w| w.tabs.len()) + 1;
            let title = format!("Note {n}");
            let body = format!(
                "# {title}\n\nPersistent scratch note | saved automatically with zero nagging.\n"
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
            persist_session_state(SessionSaveScope::SameWorkspace);
            toast_status.set(SharedString::from(format!("Created Buffer Note: {title}")));
        }
        CommandId::NewWorkspace => {
            wb.update(|w| {
                let n = w.workspaces.len() + 1;
                let color = next_workspace_color(n);
                w.create_workspace(format!("Workspace {n}"), color);
            });
            sync_active_tab_into_signals(&cx_dispatch);
            close_ws_dialogs();
            toast_status.set(SharedString::from("Created new Workspace"));
        }
        CommandId::HibernateWorkspaces => {
            let mut slept = 0;
            wb.update(|w| slept = w.hibernate_background_workspaces());
            let (cur_ws, active_tabs, active_raw, active_has_typst) = wb.with_untracked(|w| {
                let ids = w.active_workspace_tab_ids();
                let raw: HashSet<u64> = ids.iter().map(|t| t.0).collect();
                (w.active_workspace, ids, raw, w.active_workspace_has_typst())
            });
            inproc_pending.update(|m| m.retain(|tid, _| active_tabs.contains(tid)));
            inproc_zoom_pending.update(|slot| {
                if slot
                    .as_ref()
                    .is_some_and(|(tid, ..)| !active_tabs.contains(tid))
                {
                    *slot = None;
                }
            });
            text_layer_loading_tabs.update(|set| set.retain(|raw| active_raw.contains(raw)));
            preview_area.update(|p| {
                let _ = p.switch_workspace(cur_ws, cur_ws, &active_tabs);
            });
            let report = services_dispatch.with_mut(|mut s| {
                s.hibernate_inactive_workspace_resources(&active_raw, active_has_typst)
            });
            let stopped = report.total_stopped();
            toast_status.set(SharedString::from(if slept > 0 || stopped > 0 {
                format!(
                    "Hibernated {slept} tab(s), stopped {stopped} background worker(s) (0 activity)"
                )
            } else {
                "All inactive workspaces hibernated (0 activity)".to_owned()
            }));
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
            if let Some(toggle_fn) = settings_toggle_handler.get() {
                toggle_fn();
            }
        }
        CommandId::CompileTypstNow => {
            wb.update(|w| w.set_tile_layout(TileLayout::Vertical));
            open_preview_for_active_tab();
        }
        CommandId::ToggleTypstPreviewDarkMode => {
            let next = !typst_preview_dark.get_untracked();
            typst_preview_dark.set(next);
            let next_bg = if next {
                let cur = typst_preview_bg_theme.get_untracked();
                if cur.is_dark() {
                    cur
                } else {
                    PreviewBackgroundTheme::Dark
                }
            } else {
                PreviewBackgroundTheme::Original
            };
            typst_preview_bg_theme.set(next_bg);
            services_dispatch.with_mut(|mut s| {
                s.save_typst_preview_dark_mode(next);
                s.save_typst_preview_bg_theme(next_bg.id());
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
            let saved = set_typst_icon_size_debounced(next);
            toast_status.set(SharedString::from(format!("Typst icon size: {saved}px")));
        }
        CommandId::DecreaseTypstIconSize => {
            let next = typst_icon_size_px
                .get_untracked()
                .saturating_sub(settings::TYPST_ICON_SIZE_STEP);
            let saved = set_typst_icon_size_debounced(next);
            toast_status.set(SharedString::from(format!("Typst icon size: {saved}px")));
        }
        CommandId::ResetTypstIconSize => {
            let saved = set_typst_icon_size_debounced(settings::TYPST_ICON_SIZE_DEFAULT);
            toast_status.set(SharedString::from(format!(
                "Typst icon size reset: {saved}px"
            )));
        }
        CommandId::TypstPreviewZoomIn => {
            if is_symbols_panel_zoom_target() {
                let step = i16::try_from(settings::TYPST_SYMBOL_BOX_SIZE_STEP).unwrap_or(6);
                let next_px = settings::step_typst_symbol_box_size(
                    typst_symbol_box_size_px.get_untracked(),
                    step,
                );
                set_typst_symbol_box_size(next_px);
                toast_status.set(SharedString::from(format!("Symbol boxes: {next_px}px")));
                return;
            }
            // Keyboard text & preview zoom in (`Ctrl++` / `Ctrl+=`): commits crisp editor text
            // synchronously on Frame 0 without re-rasterizing toolbar/sidebar SVG icons.
            preview_fit_width.set(false);
            let next_pct = typst_zoom.get_untracked().saturating_add(15).clamp(50, 300);
            typst_zoom.set(next_pct);
            if !preview_area.with_untracked(|p| p.is_open()) {
                typst_zoom_f32.set(next_pct as f32);
            }
            let target_pt = apply_editor_zoom_to(editor_target_font_pt.get_untracked() + 1.5);
            toast_status.set(SharedString::from(format!(
                "Zoom: {}% ({:.1}pt)",
                next_pct, target_pt
            )));
        }
        CommandId::TypstPreviewZoomOut => {
            if is_symbols_panel_zoom_target() {
                let step = i16::try_from(settings::TYPST_SYMBOL_BOX_SIZE_STEP).unwrap_or(6);
                let next_px = settings::step_typst_symbol_box_size(
                    typst_symbol_box_size_px.get_untracked(),
                    -step,
                );
                set_typst_symbol_box_size(next_px);
                toast_status.set(SharedString::from(format!("Symbol boxes: {next_px}px")));
                return;
            }
            // Keyboard text & preview zoom out (`Ctrl+-`): commits crisp editor text
            // synchronously on Frame 0 without re-rasterizing toolbar/sidebar SVG icons.
            preview_fit_width.set(false);
            let next_pct = typst_zoom.get_untracked().saturating_sub(15).clamp(50, 300);
            typst_zoom.set(next_pct);
            if !preview_area.with_untracked(|p| p.is_open()) {
                typst_zoom_f32.set(next_pct as f32);
            }
            let target_pt = apply_editor_zoom_to(editor_target_font_pt.get_untracked() - 1.5);
            toast_status.set(SharedString::from(format!(
                "Zoom: {}% ({:.1}pt)",
                next_pct, target_pt
            )));
        }
        CommandId::TypstPreviewZoomReset => {
            if is_symbols_panel_zoom_target() {
                let default_px = settings::TYPST_SYMBOL_BOX_SIZE_DEFAULT;
                set_typst_symbol_box_size(default_px);
                toast_status.set(SharedString::from(format!(
                    "Symbol boxes reset: {default_px}px"
                )));
                return;
            }
            // Keyboard text & preview zoom reset (`Ctrl+0`): resets editor text and preview
            // cleanly back to default scale without re-rasterizing toolbar/sidebar icons.
            preview_fit_width.set(false);
            typst_zoom.set(100);
            if !preview_area.with_untracked(|p| p.is_open()) {
                typst_zoom_f32.set(100.0);
            }
            let _ = apply_editor_zoom_to(DEFAULT_EDITOR_FONT_PT);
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
        CommandId::OpenDirectoryBuffer => {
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
            let content = format!("# Editable directory buffer\n{listing}\n");
            flush_live_buffer_to_workbench(&cx_dispatch);
            wb.update(|w| {
                w.open_tab(
                    "dir://workspace",
                    "text",
                    content.clone(),
                    TabKind::DirectoryBuffer {
                        dir_path: ".".to_owned(),
                    },
                    false,
                );
            });
            sync_active_tab_into_signals(&cx_dispatch);
            toast_status.set(SharedString::from("Opened editable directory buffer"));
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
                begin_select_anchor.set(None);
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
            let default_dir = wb
                .with_untracked(|w| {
                    w.active_tab().and_then(|t| match &t.kind {
                        TabKind::File { path: Some(p) } => {
                            std::path::Path::new(p).parent().map(PathBuf::from)
                        }
                        TabKind::BufferNote { .. } => {
                            Some(services.with(|s| s.scratch_home_dir.clone()))
                        }
                        _ => None,
                    })
                })
                .unwrap_or_else(|| services.with(|s| s.scratch_home_dir.clone()));
            let content = buffer_text.get_untracked();
            let active_tid = wb.with_untracked(|w| w.active_tab().map(|t| t.id));
            toast_status.set(SharedString::from("Opening Save As dialog..."));
            spawn(async move {
                let _ = std::fs::create_dir_all(&default_dir);
                if let Ok(Some(dest)) = file_dialog()
                    .file_name(default_name)
                    .directory(default_dir)
                    .save_file()
                    .await
                {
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
                            persist_session_state(SessionSaveScope::SameWorkspace);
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
                let _ = set_clipboard_text(path_for_clip).await;
            });
            toast_status.set(SharedString::from(format!("Copied path: {path_label}")));
        }
        CommandId::CloseFolder => {
            let fallback = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let name = services_dispatch.with_mut(|mut s| s.open_workspace_folder(fallback));
            expanded_dirs.set(HashSet::new());
            workspace_root_rev.update(|r| *r += 1);
            persist_session_state(SessionSaveScope::WorkspaceSwitched);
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
        CommandId::OpenFindInFile => {
            home_open.set(false);
            let sel = editor_ref
                .api::<EditorApi>()
                .map(|api| api.selected_text())
                .unwrap_or_default();
            find_bar.update(|fb| fb.open_with(false, &sel));
        }
        CommandId::OpenReplaceInFile => {
            home_open.set(false);
            let sel = editor_ref
                .api::<EditorApi>()
                .map(|api| api.selected_text())
                .unwrap_or_default();
            find_bar.update(|fb| fb.open_with(true, &sel));
        }
        CommandId::FindNextMatch => {
            let has_query = find_bar.with_untracked(|fb| !fb.query.is_empty());
            if !has_query {
                let sel = editor_ref
                    .api::<EditorApi>()
                    .map(|api| api.selected_text())
                    .unwrap_or_default();
                find_bar.update(|fb| fb.open_with(false, &sel));
            } else {
                if !find_bar.with_untracked(|fb| fb.open) {
                    find_bar.update(|fb| fb.open = true);
                }
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.run(EditorCommand::FindNext);
                }
            }
        }
        CommandId::FindPrevMatch => {
            let has_query = find_bar.with_untracked(|fb| !fb.query.is_empty());
            if !has_query {
                let sel = editor_ref
                    .api::<EditorApi>()
                    .map(|api| api.selected_text())
                    .unwrap_or_default();
                find_bar.update(|fb| fb.open_with(false, &sel));
            } else {
                if !find_bar.with_untracked(|fb| fb.open) {
                    find_bar.update(|fb| fb.open = true);
                }
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.run(EditorCommand::FindPrevious);
                }
            }
        }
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
        CommandId::TypstToggleBold => run_inline_format(
            InlineFormatKind::Bold,
            "Toggled bold (*...*)",
            "Toggled bold (**...**)",
        ),
        CommandId::TypstToggleItalic => run_inline_format(
            InlineFormatKind::Italic,
            "Toggled italic (_..._)",
            "Toggled italic (*...*)",
        ),
        CommandId::TypstToggleUnderline => run_inline_format(
            InlineFormatKind::Underline,
            "Toggled underline",
            "Toggled underline",
        ),
        CommandId::TypstToggleHighlight => run_inline_format(
            InlineFormatKind::Highlight,
            "Toggled highlight",
            "Toggled highlight",
        ),
        CommandId::TypstToggleStrike => run_inline_format(
            InlineFormatKind::Strikethrough,
            "Toggled strikethrough",
            "Toggled strikethrough",
        ),
        CommandId::TypstToggleSuper => run_inline_format(
            InlineFormatKind::Superscript,
            "Toggled superscript",
            "Toggled superscript",
        ),
        CommandId::TypstToggleSub => run_inline_format(
            InlineFormatKind::Subscript,
            "Toggled subscript",
            "Toggled subscript",
        ),
        CommandId::TypstToggleInlineCode => run_inline_format(
            InlineFormatKind::InlineCode,
            "Toggled inline code",
            "Toggled inline code",
        ),
        CommandId::TypstToggleInlineMath => run_inline_format(
            InlineFormatKind::InlineMath,
            "Toggled inline math ($...$)",
            "Toggled inline math ($...$)",
        ),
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
                let is_md = is_markdown_language(active_lang.get_untracked().as_str());
                let (plan, msg) = if is_md {
                    (
                        adjust_markdown_heading_level(&src, &sels, delta),
                        "Adjusted Markdown heading level",
                    )
                } else {
                    (
                        adjust_heading_level(&src, &sels, delta),
                        "Adjusted Typst heading level",
                    )
                };
                if !plan.edits.is_empty() {
                    apply_typst_edit_plan(plan, msg);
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
                let is_md = is_markdown_language(active_lang.get_untracked().as_str());
                let (plan, msg) = if is_md {
                    (
                        cycle_markdown_list(&src, &sels),
                        "Cycled Markdown list type",
                    )
                } else {
                    let cfg = services_dispatch.with(|s| s.user_settings.list_edit_config());
                    (
                        cycle_typst_list(&src, &sels, &cfg),
                        "Cycled Typst list type",
                    )
                };
                if !plan.edits.is_empty() {
                    apply_typst_edit_plan(plan, msg);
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
                let is_md = is_markdown_language(active_lang.get_untracked().as_str());
                let (plan, msg) = if is_md {
                    (
                        toggle_markdown_inline(&src, &sels, InlineFormatKind::InlineMath),
                        "Toggled inline math ($...$)",
                    )
                } else {
                    (wrap_inline_math(&src, &sels), "Inserted Typst inline math")
                };
                if !plan.edits.is_empty() || !plan.selections.is_empty() {
                    apply_typst_edit_plan(plan, msg);
                }
            }
        }
        CommandId::DocInsertLink
        | CommandId::DocToggleDisplayMath
        | CommandId::DocToggleCodeBlock
        | CommandId::DocToggleBlockquote
        | CommandId::DocToggleTaskCheckbox
        | CommandId::DocInsertHorizontalRule
        | CommandId::DocHeading1
        | CommandId::DocHeading2
        | CommandId::DocHeading3
        | CommandId::DocHeading4
        | CommandId::DocHeading5
        | CommandId::DocHeading6 => {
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
                let is_typst = active_lang.get_untracked().as_str() == "typst";
                let (plan, msg) = match cmd {
                    CommandId::DocInsertLink => (
                        insert_or_wrap_link(&src, &sels, is_typst),
                        if is_typst {
                            "Inserted Typst link (#link)"
                        } else {
                            "Inserted Markdown link"
                        },
                    ),
                    CommandId::DocToggleDisplayMath => (
                        toggle_display_math(&src, &sels, is_typst),
                        "Toggled display math block",
                    ),
                    CommandId::DocToggleCodeBlock => {
                        (toggle_code_block(&src, &sels), "Toggled fenced code block")
                    }
                    CommandId::DocToggleBlockquote => (
                        toggle_blockquote(&src, &sels, is_typst),
                        "Toggled blockquote",
                    ),
                    CommandId::DocToggleTaskCheckbox => {
                        (toggle_task_checkbox(&src, &sels), "Toggled task checkbox")
                    }
                    CommandId::DocInsertHorizontalRule => (
                        insert_horizontal_rule(&src, &sels, is_typst),
                        "Inserted horizontal rule",
                    ),
                    CommandId::DocHeading1 => (
                        set_heading_level(&src, &sels, 1, is_typst),
                        "Toggled Heading 1",
                    ),
                    CommandId::DocHeading2 => (
                        set_heading_level(&src, &sels, 2, is_typst),
                        "Toggled Heading 2",
                    ),
                    CommandId::DocHeading3 => (
                        set_heading_level(&src, &sels, 3, is_typst),
                        "Toggled Heading 3",
                    ),
                    CommandId::DocHeading4 => (
                        set_heading_level(&src, &sels, 4, is_typst),
                        "Toggled Heading 4",
                    ),
                    CommandId::DocHeading5 => (
                        set_heading_level(&src, &sels, 5, is_typst),
                        "Toggled Heading 5",
                    ),
                    CommandId::DocHeading6 => (
                        set_heading_level(&src, &sels, 6, is_typst),
                        "Toggled Heading 6",
                    ),
                    _ => unreachable!(),
                };
                if !plan.edits.is_empty() || !plan.selections.is_empty() {
                    apply_typst_edit_plan(plan, msg);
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
            preview_fit_width.set(true);
            let (vw, _) = preview_viewport_size.get_untracked();
            let slide = typst_slide_mode.get_untracked();
            if let Some(pct) = typst_live.with_untracked(|st| {
                st.pages
                    .first()
                    .map(|p| compute_fit_width_zoom(p, vw, slide))
            }) {
                typst_zoom_f32.set(pct);
                typst_zoom.set(pct.round().clamp(50.0, 300.0) as u32);
                toast_status.set(SharedString::from(format!("Preview Fit Width ({pct:.0}%)")));
            }
        }
        CommandId::TypstPreviewFitPage => {
            preview_fit_width.set(false);
            let (vw, vh) = preview_viewport_size.get_untracked();
            let slide = typst_slide_mode.get_untracked();
            if let Some(pct) = typst_live.with_untracked(|st| {
                st.pages
                    .first()
                    .map(|p| compute_fit_page_zoom(p, vw, vh, slide))
            }) {
                let rounded = pct.round().clamp(50.0, 300.0) as u32;
                typst_zoom.set(rounded);
                if !preview_area.with_untracked(|p| p.is_open()) {
                    typst_zoom_f32.set(pct);
                }
                toast_status.set(SharedString::from(format!("Preview Fit Page ({rounded}%)")));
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
                // Quick Fix (`Ctrl+.`): if cursor sits on a misspelled word, open the
                // offline Spell Quick-Fix popover immediately (works in every filetype!).
                if spell_check_enabled.get_untracked() {
                    let spell_at_caret = live_spell_issues.with_untracked(|list| {
                        list.iter()
                            .find(|i| {
                                i.line == sel.head.line
                                    && sel.head.column >= i.start_col
                                    && sel.head.column <= i.end_col
                            })
                            .cloned()
                    });
                    if let Some(issue) = spell_at_caret {
                        let (clamped_x, clamped_y) = clamp_editor_popover(x, y, 304.0, 340.0);
                        spell_quick_fix.set(SpellQuickFixState {
                            open: true,
                            x: clamped_x,
                            y: clamped_y,
                            issue: Some(issue),
                        });
                        return;
                    }
                }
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
        CommandId::TypstShowHover => {
            let (pos, x, y, line_h) = editor_ref.api::<EditorApi>().map_or(
                (EditorPosition::default(), 280.0, 140.0, 20.0),
                |api| {
                    let p = api
                        .selections()
                        .last()
                        .map_or_else(EditorPosition::default, |s| s.head);
                    let (cx, cy, ch) = api.caret_bounds().map_or((280.0, 140.0, 20.0), |b| {
                        (
                            b.page_bounds.origin.x.0,
                            b.page_bounds.origin.y.0,
                            b.page_bounds.size.height.0.max(18.0),
                        )
                    });
                    (p, cx, cy, ch)
                },
            );
            trigger_typst_hover_at(pos.line, pos.column, x, y, line_h, true);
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
                    "Click any inline color swatch square, Alt+Click a color, or press Ctrl+Alt+C on a color literal",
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
                            "Profile saved ({}): {summary}",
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
        CommandId::ToggleRememberLastSession => {
            let next = !remember_last_session.get_untracked();
            remember_last_session.set(next);
            save_typst_experience();
            toast_status.set(SharedString::from(if next {
                "Remember Last Workspace & Document: ON"
            } else {
                "Remember Last Workspace & Document: OFF"
            }));
        }
        CommandId::OpenFuzzyPickerFiles => open_fuzzy_picker(FuzzyPickerTab::Files),
        CommandId::OpenFuzzyPickerGrep => open_fuzzy_picker(FuzzyPickerTab::Grep),
        CommandId::OpenFuzzyPickerBuffers => open_fuzzy_picker(FuzzyPickerTab::Buffers),
        CommandId::OpenFuzzyPickerSymbols => open_fuzzy_picker(FuzzyPickerTab::Symbols),
        CommandId::OpenFuzzyPickerGit => open_fuzzy_picker(FuzzyPickerTab::Git),
        CommandId::OpenWorkspaceReplace => {
            quick_open.set(false);
            if settings_fallback_open.get_untracked() {
                settings_fallback_open.set(false);
                settings_open.set(false);
            }
            fuzzy_picker.update(|f| f.open = false);
            workspace_replace.update(|g| {
                g.open = true;
                g.animate_open = cursor_motion_enabled.get_untracked();
                if g.status_message.is_empty() {
                    g.status_message =
                        "Enter a pattern and press Enter to preview matches.".to_owned();
                }
            });
            if !replace_find_pattern.get_untracked().is_empty() {
                run_workspace_replace_preview();
            }
        }
        CommandId::ToggleDiagnosticsDrawer => {
            trigger_panel_resize_animation(resolve_motion_mode());
            let next = !diagnostics_open.get_untracked();
            diagnostics_open.set(next);
            if next {
                refresh_diagnostics_items();
            }
        }
        CommandId::StartFlashJump => {
            flash_query.set(String::new());
            flash_state.update(FlashJumpState::open);
            toast_status.set(SharedString::from(
                "Flash Jump: type target text, then click a label or press Enter",
            ));
        }
        CommandId::ToggleFocusDimMode => {
            let next = !focus_dim_enabled.get_untracked();
            focus_dim_enabled.set(next);
            toast_status.set(SharedString::from(if next {
                "Zen Focus Dimming: ON (Alt+Shift+Z)"
            } else {
                "Zen Focus Dimming: OFF"
            }));
        }
        CommandId::ToggleAutoPairs => {
            let next = !auto_pairs_enabled.get_untracked();
            auto_pairs_enabled.set(next);
            toast_status.set(SharedString::from(if next {
                "Universal Auto-Pairs: ON"
            } else {
                "Universal Auto-Pairs: OFF"
            }));
        }
        CommandId::SurroundSelectionParens => {
            surround_selection_with('(', "Surrounded selection with (...)");
        }
        CommandId::SurroundSelectionQuotes => {
            surround_selection_with('"', "Surrounded selection with \"...\"");
        }
        CommandId::SurroundSelectionBrackets => {
            surround_selection_with('[', "Surrounded selection with [...]");
        }
        CommandId::ToggleGitBlameInline => {
            let next = !git_blame_enabled.get_untracked();
            git_blame_enabled.set(next);
            if next {
                refresh_git_workspace_and_buffer();
            }
            toast_status.set(SharedString::from(if next {
                "Active-Line Git Blame: ON"
            } else {
                "Active-Line Git Blame: OFF"
            }));
        }
        CommandId::ToggleCursorMotion => {
            let next = !cursor_motion_enabled.get_untracked();
            cursor_motion_enabled.set(next);
            if !next {
                cursor_rig.reset();
            }
            save_typst_experience();
            toast_status.set(SharedString::from(if next {
                "Cursor Motion: ON (Cursor Trail, Panels & Modals)"
            } else {
                "Cursor Motion: OFF"
            }));
        }
        CommandId::CycleCursorAnimationStyle => {
            let next = cursor_motion_style.get_untracked().next();
            cursor_motion_style.set(next);
            save_typst_experience();
            toast_status.set(SharedString::from(format!(
                "Cursor Motion Style: {}",
                next.label()
            )));
        }
        CommandId::OpenInsertDateTimeModal => {
            datetime_pattern_input.set(datetime_default_format.get_untracked());
            datetime_modal_open.set(true);
        }
        CommandId::QuickInsertDateTime => {
            let pat = datetime_default_format.get_untracked();
            let tz = datetime_tz_mode.get_untracked();
            let rendered = format_now(&pat, tz).rendered;
            insert_snippet_at_caret(rendered.clone(), "Inserted date & time");
            toast_status.set(SharedString::from(format!("Inserted: {rendered}")));
        }
        CommandId::ToggleStickyScroll => {
            let next = !sticky_scroll_enabled.get_untracked();
            sticky_scroll_enabled.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Sticky Scroll: ON (Alt+Shift+G)"
            } else {
                "Sticky Scroll: OFF"
            }));
        }
        CommandId::ToggleAutoHighlightWord => {
            let next = !auto_highlight_word_enabled.get_untracked();
            auto_highlight_word_enabled.set(next);
            if !next {
                word_match_summary.set(WordMatchSummary::default());
            }
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Auto-Highlight Matching Word: ON"
            } else {
                "Auto-Highlight Matching Word: OFF"
            }));
        }
        CommandId::ToggleRainbowBrackets => {
            let next = !rainbow_brackets_enabled.get_untracked();
            rainbow_brackets_enabled.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Rainbow Bracket Pair Colorization: ON"
            } else {
                "Rainbow Bracket Pair Colorization: OFF"
            }));
        }
        CommandId::ToggleInlineDiffHunk => {
            if inline_diff_peek.with_untracked(|d| d.open) {
                inline_diff_peek.update(|d| d.open = false);
            } else {
                open_or_refresh_inline_diff(true);
            }
        }
        CommandId::OpenSplitDiff => {
            open_split_diff_for(SplitDiffSource::GitHead, None);
        }
        CommandId::OpenFileTimeline => {
            open_file_timeline();
        }
        CommandId::ToggleMinimap => {
            let next = !minimap_enabled.get_untracked();
            minimap_enabled.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Code Map (Minimap): Shown (Alt+Shift+N)"
            } else {
                "Code Map (Minimap): Hidden"
            }));
        }
        CommandId::ToggleColorSwatches => {
            let next = !color_swatches_enabled.get_untracked();
            color_swatches_enabled.set(next);
            persist_editor_prefs();
            toast_status.set(SharedString::from(if next {
                "Universal Inline Color Swatches: ON"
            } else {
                "Universal Inline Color Swatches: OFF"
            }));
        }
        CommandId::OpenProjectColorPalette => {
            open_project_color_palette();
        }
        CommandId::OpenMultibuffer => {
            open_multibuffer(MultibufferSource::WorkspaceSearch);
        }
        CommandId::PeekDefinition => {
            open_peek_definition();
        }
        CommandId::OpenTasksRunner => {
            open_tasks_runner();
        }
    };

    let main_host_window = stored(nsh_core::element::desktop::current_window());
    // Sync NSH v0.11.1's native cross-platform `WindowAttributes::capture` across both the main
    // window and any detached Settings window so popups/menus/tooltips also inherit Privacy Shield.
    effect(move || {
        let capture_allowed = !prevent_screen_capture.get();
        let mut attrs = WindowAttributes::default();
        attrs.capture = Some(capture_allowed);
        let _ = main_host_window.try_with(|w| w.set(attrs.clone()));
        let _ = detached_settings.try_with(|slot| {
            if let Some(win_ref) = slot.as_ref() {
                win_ref.set(attrs.clone());
            }
        });
    });
    let close_settings = move || {
        let _ = settings_fallback_open.try_set(false);
        let _ = settings_open.try_set(false);
        if let Some(win_ref) = detached_settings.try_with(Option::take).flatten() {
            win_ref.close();
        }
        let _ = main_host_window.try_with(|w| w.focus());
        if let Some(api) = editor_ref.api::<nsh_base::EditorApi>() {
            api.focus();
        }
    };

    let probe_settings_toolchain = move || {
        let already_probed = services.with(|s| s.typst_toolchain_probed);
        if already_probed {
            let (det_typst, det_tinymist, pid) = services.with(|s| {
                let p = s
                    .tinymist_lsp
                    .as_ref()
                    .and_then(|lsp| lsp.is_running().then(|| lsp.pid()));
                (s.detected_typst.clone(), s.detected_tinymist.clone(), p)
            });
            typst_live.update(|st| {
                st.detected_typst = det_typst;
                st.detected_tinymist = det_tinymist;
                st.tinymist_pid = pid;
            });
        } else {
            let custom_typst = services.with(|s| s.user_settings.typst_binary_path.clone());
            let custom_tinymist = services.with(|s| s.user_settings.tinymist_binary_path.clone());
            spawn(async move {
                let (det_t, det_tm) = blocking(move || {
                    let t_opt = if custom_typst.trim().is_empty() {
                        None
                    } else {
                        Some(custom_typst.trim())
                    };
                    let tm_opt = if custom_tinymist.trim().is_empty() {
                        None
                    } else {
                        Some(custom_tinymist.trim())
                    };
                    (
                        ecclesia_typst::detect_typst_binary(t_opt),
                        ecclesia_typst::detect_tinymist_binary(tm_opt),
                    )
                })
                .await
                .unwrap_or((None, None));
                services.with_mut(|mut s| {
                    s.typst_binary_probed = true;
                    s.typst_toolchain_probed = true;
                    s.detected_typst = det_t.clone();
                    s.detected_tinymist = det_tm.clone();
                });
                let pid = services.with(|s| {
                    s.tinymist_lsp
                        .as_ref()
                        .and_then(|lsp| lsp.is_running().then(|| lsp.pid()))
                });
                typst_live.update(|st| {
                    st.detected_typst = det_t;
                    st.detected_tinymist = det_tm;
                    st.tinymist_pid = pid;
                });
            });
        }
    };

    let build_settings_body = move || {
        let modal_state = SettingsModalState {
            active_category: settings_category,
            search_query: settings_search_query,
            family_idx,
            dark_mode,
            app_icon_style,
            rail_icon_pack,
            toolbar_icon_style,
            sync_icons_with_theme,
            typst_path_input,
            tinymist_path_input,
            typst_icon_size_px,
            tab_icon_size_px,
            start_page_icon_size_px,
            start_page_font_size_px,
            ui_zoom_pct,
            ui_font_size_px,
            live_state: typst_live,
            experience: typst_experience,
            editor: EditorPreferencesSettings {
                editor_font_family,
                editor_font_size,
                word_wrap,
                show_line_numbers,
                scroll_beyond_last_line,
                scroll_beyond_last_line_count,
                current_line_style,
                show_whitespaces,
                spell_check_enabled,
                auto_pairs_enabled,
                git_blame_enabled,
                focus_dim_enabled,
                input_profile,
                typst_auto_compile,
                markdown_auto_preview,
                preview_bg_theme: typst_preview_bg_theme,
                offline_mode,
                prevent_screen_capture,
                workspace_trusted,
                sticky_scroll_enabled,
                auto_highlight_word_enabled,
                rainbow_brackets_enabled,
                minimap_enabled,
                color_swatches_enabled,
                local_history_enabled,
                scratch_home_dir,
                explorer_hide_binaries,
            },
        };
        settings_window_body_view(
            modal_state,
            move |idx| {
                family_idx.set(idx % FAMILIES.len());
                apply_current_theme();
                let label = FAMILIES[idx % FAMILIES.len()].label;
                toast_status.set(SharedString::from(format!("Theme: {label}")));
            },
            move |next_dark: bool| {
                if dark_mode.get_untracked() != next_dark {
                    dark_mode.set(next_dark);
                    apply_current_theme();
                    toast_status.set(SharedString::from(if next_dark {
                        "Appearance: Dark Mode"
                    } else {
                        "Appearance: Light Mode"
                    }));
                }
            },
            move |style: AppIconStyle| {
                app_icon_style.set(style);
                let sync_shortcuts = services.with_mut(|mut s| {
                    s.save_app_icon_style(style);
                    s.use_global_settings
                });
                apply_os_app_icon(style, sync_shortcuts);
                spawn(async {
                    next_frame().await;
                    refresh_open_window_icons();
                });
                toast_status.set(SharedString::from(format!("App Icon: {}", style.label())));
            },
            move |pack: RailIconPack| {
                rail_icon_pack.set(pack);
                services.with_mut(|mut s| s.save_rail_icon_pack(pack));
                toast_status.set(SharedString::from(format!(
                    "Sidebar Icons: {}",
                    pack.label()
                )));
            },
            move |style: ToolbarIconStyle| {
                toolbar_icon_style.set(style);
                set_toolbar_icon_style(style);
                services.with_mut(|mut s| s.save_toolbar_icon_style(style));
                apply_theme_tokens_only();
                toast_status.set(SharedString::from(format!(
                    "Toolbar & Panel Icons: {}",
                    style.label()
                )));
            },
            move |enabled: bool| {
                set_icons_follow_theme(enabled);
                services.with_mut(|mut s| s.save_sync_icons_with_theme(enabled));
                apply_current_theme();
                toast_status.set(SharedString::from(if enabled {
                    "Icon colors now sync with active theme"
                } else {
                    "Icon colors set to signature vivid palette"
                }));
            },
            move |choice: PreviewBackgroundTheme| {
                typst_preview_bg_theme.set(choice);
                typst_preview_dark.set(choice.is_dark());
                services.with_mut(|mut s| {
                    s.save_typst_preview_bg_theme(choice.id());
                    s.save_typst_preview_dark_mode(choice.is_dark());
                });
                toast_status.set(SharedString::from(format!(
                    "Preview Background: {}",
                    choice.label()
                )));
            },
            move |size_px: u16| {
                let saved = services.with_mut(|mut s| s.save_typst_icon_size(size_px));
                typst_icon_size_px.set(saved);
                toast_status.set(SharedString::from(format!(
                    "Toolbar & sidebar icon size: {saved}px"
                )));
            },
            move |size_px: u16| {
                let saved = services.with_mut(|mut s| s.save_tab_icon_size(size_px));
                tab_icon_size_px.set(saved);
                toast_status.set(SharedString::from(format!(
                    "Open tab filetype icon size: {saved}px"
                )));
            },
            move |zoom_pct: u16| {
                let saved = services.with_mut(|mut s| s.save_ui_zoom_pct(zoom_pct));
                ui_zoom_pct.set(saved);
                apply_os_ui_scale(saved, ui_font_size_px.get_untracked());
                toast_status.set(SharedString::from(format!("Interface scale: {saved}%")));
            },
            move |font_px: u16| {
                let saved = services.with_mut(|mut s| s.save_ui_font_size_px(font_px));
                ui_font_size_px.set(saved);
                apply_os_ui_scale(ui_zoom_pct.get_untracked(), saved);
                toast_status.set(SharedString::from(format!("UI font size: {saved}px")));
            },
            move |size_px: u16| {
                let saved = services.with_mut(|mut s| s.save_start_page_icon_size(size_px));
                start_page_icon_size_px.set(saved);
                toast_status.set(SharedString::from(format!(
                    "Home Page icon size: {saved}px"
                )));
            },
            move |size_px: u16| {
                let saved = services.with_mut(|mut s| s.save_start_page_font_size(size_px));
                start_page_font_size_px.set(saved);
                toast_status.set(SharedString::from(format!(
                    "Home Page font size: {saved}px"
                )));
            },
            move |family: String| {
                let cleaned = if family.trim().is_empty() {
                    "Maple Mono NF".to_owned()
                } else {
                    family.trim().to_owned()
                };
                editor_font_family.set(cleaned.clone());
                persist_editor_prefs();
                toast_status.set(SharedString::from(format!("Editor font family: {cleaned}")));
            },
            move |pt: f32| {
                let clamped = pt.clamp(9.0, 28.0);
                editor_zoom_seq.update(|v| *v = v.wrapping_add(1));
                editor_target_font_pt.set(clamped);
                editor_font_size.set(clamped);
                editor_decoration_font_pt.set(clamped);
                persist_editor_prefs();
                toast_status.set(SharedString::from(format!(
                    "Editor font size: {clamped:.1}pt"
                )));
            },
            move |profile: InputProfile| {
                input_profile.set(profile);
                persist_editor_prefs();
                let label = match profile {
                    InputProfile::Standard => "Standard",
                    InputProfile::Modal => "Modal",
                    InputProfile::Hybrid => "Hybrid",
                };
                toast_status.set(SharedString::from(format!("Input Mode: {label}")));
            },
            persist_editor_prefs,
            save_typst_experience,
            move |raw_path: String| {
                let trimmed = raw_path.trim();
                if trimmed.is_empty() {
                    match services.with_mut(|mut s| s.reset_scratch_home_dir()) {
                        Ok(applied) => {
                            scratch_home_dir.set(applied.display().to_string());
                            notes_revision.update(|v| *v += 1);
                            toast_status.set(SharedString::from(format!(
                                "Reset Scratch / Home folder: {}",
                                applied.display()
                            )));
                        }
                        Err(err) => toast_status.set(SharedString::from(err)),
                    }
                } else {
                    let expanded = expand_tilde_path(trimmed);
                    match services.with_mut(|mut s| s.set_scratch_home_dir(expanded)) {
                        Ok(applied) => {
                            scratch_home_dir.set(applied.display().to_string());
                            notes_revision.update(|v| *v += 1);
                            toast_status.set(SharedString::from(format!(
                                "Scratch / Home folder saved: {}",
                                applied.display()
                            )));
                        }
                        Err(err) => toast_status.set(SharedString::from(err)),
                    }
                }
            },
            move || dispatch(CommandId::ChooseScratchHomeFolder),
            move || match services.with_mut(|mut s| s.reset_scratch_home_dir()) {
                Ok(applied) => {
                    scratch_home_dir.set(applied.display().to_string());
                    notes_revision.update(|v| *v += 1);
                    toast_status.set(SharedString::from(format!(
                        "Reset Scratch / Home folder: {}",
                        applied.display()
                    )));
                }
                Err(err) => toast_status.set(SharedString::from(err)),
            },
            move || {
                close_settings();
                dispatch(CommandId::OpenScratchHomeFolder);
            },
            move || dispatch(CommandId::ToggleScreenCaptureProtection),
            move || dispatch(CommandId::ToggleOfflineMode),
            move || {
                let trusted = services.with_mut(|mut s| s.toggle_workspace_trust());
                workspace_trusted.set(trusted);
                toast_status.set(SharedString::from(if trusted {
                    "Workspace Trusted"
                } else {
                    "Workspace Restricted Mode"
                }));
            },
            save_toolchain_paths,
            auto_detect_toolchain_paths,
            move || {
                let path = services.with(|s| s.ensure_settings_file_path());
                close_settings();
                if open_local_path(path.clone()) {
                    toast_status.set(SharedString::from(format!("Opened {}", path.display())));
                }
            },
            move || {
                let defaults = services.with_mut(|mut s| s.reset_user_settings());
                family_idx.set(
                    FAMILIES
                        .iter()
                        .position(|f| f.id == defaults.theme_family_id)
                        .unwrap_or(0),
                );
                dark_mode.set(defaults.dark_mode);
                apply_theme_tokens_only();
                app_icon_style.set(AppIconStyle::Icon01);
                let sync_shortcuts = services.with(|s| s.use_global_settings);
                apply_os_app_icon(AppIconStyle::Icon01, sync_shortcuts);
                prevent_screen_capture.set(defaults.prevent_screen_capture);
                let _ = apply_os_privacy_shield(defaults.prevent_screen_capture);
                rail_icon_pack.set(RailIconPack::EcclesiaModel);
                toolbar_icon_style.set(ToolbarIconStyle::EcclesiaModel);
                set_toolbar_icon_style(ToolbarIconStyle::EcclesiaModel);
                sync_icons_with_theme.set(defaults.sync_icons_with_theme);
                set_icons_follow_theme(defaults.sync_icons_with_theme);
                apply_theme_tokens_only();
                typst_icon_size_px.set(defaults.clamped_typst_icon_size());
                tab_icon_size_px.set(defaults.clamped_tab_icon_size());
                start_page_icon_size_px.set(defaults.clamped_start_page_icon_size());
                start_page_font_size_px.set(defaults.clamped_start_page_font_size());
                let default_ui_zoom = defaults.clamped_ui_zoom_pct();
                let default_ui_font = defaults.clamped_ui_font_size_px();
                ui_zoom_pct.set(default_ui_zoom);
                ui_font_size_px.set(default_ui_font);
                apply_os_ui_scale(default_ui_zoom, default_ui_font);
                typst_symbol_box_save_seq.update(|v| *v = v.wrapping_add(1));
                typst_symbol_box_size_px.set(defaults.clamped_typst_symbol_box_size());
                typst_symbol_show_names.set(defaults.typst_symbol_show_names);
                typst_symbol_fill_pct.set(defaults.clamped_typst_symbol_fill_pct());
                let default_scroll_beyond_count = defaults.clamped_scroll_beyond_last_line_count();
                let default_font_pt = defaults.clamped_editor_font_size_pt();
                editor_zoom_seq.update(|v| *v = v.wrapping_add(1));
                editor_target_font_pt.set(default_font_pt);
                editor_font_size.set(default_font_pt);
                editor_decoration_font_pt.set(default_font_pt);
                editor_font_family.set(defaults.editor_font_family);
                word_wrap.set(defaults.word_wrap);
                show_line_numbers.set(defaults.show_line_numbers);
                scroll_beyond_last_line.set(defaults.scroll_beyond_last_line);
                scroll_beyond_last_line_count.set(default_scroll_beyond_count);
                current_line_style.set(settings::CurrentLineStyle::from_id(
                    &defaults.current_line_style,
                ));
                show_whitespaces.set(defaults.show_whitespaces);
                spell_check_enabled.set(defaults.spell_check_enabled);
                auto_pairs_enabled.set(defaults.auto_pairs_enabled);
                git_blame_enabled.set(defaults.git_blame_enabled);
                focus_dim_enabled.set(defaults.focus_dim_enabled);
                input_profile.set(InputProfile::Standard);
                typst_auto_compile.set(defaults.typst_auto_compile);
                markdown_auto_preview.set(defaults.markdown_auto_preview);
                typst_preview_bg_theme.set(PreviewBackgroundTheme::Original);
                typst_preview_dark.set(false);
                smooth_scrolling.set(defaults.typst_smooth_scrolling);
                cursor_motion_enabled.set(defaults.cursor_motion_enabled);
                cursor_motion_style.set(CursorMotionStyle::default());
                cursor_motion_speed_pct.set(cursor_motion::clamp_cursor_speed_pct(
                    defaults.cursor_motion_speed_pct,
                ));
                math_conceal_enabled.set(defaults.typst_math_conceal_enabled);
                math_conceal_mode.set(defaults.typst_math_conceal_mode);
                auto_renumber_lists.set(defaults.typst_auto_renumber_lists);
                hover_periscope.set(defaults.typst_hover_periscope);
                preserve_images_in_dark.set(defaults.typst_preserve_images_in_dark);
                prose_shortcuts.set(defaults.typst_prose_shortcuts);
                auto_expand_math_snippets.set(defaults.typst_auto_expand_math_snippets);
                remember_last_session.set(defaults.remember_last_session);
                typst_path_input.set(defaults.typst_binary_path);
                tinymist_path_input.set(defaults.tinymist_binary_path);
                datetime_default_format.set(defaults.datetime_default_format.clone());
                datetime_pattern_input.set(defaults.datetime_default_format);
                datetime_tz_mode.set(TimeZoneMode::Local);
                datetime_custom_presets.set(defaults.datetime_custom_presets);
                sticky_scroll_enabled.set(defaults.sticky_scroll_enabled);
                auto_highlight_word_enabled.set(defaults.auto_highlight_word_enabled);
                rainbow_brackets_enabled.set(defaults.rainbow_brackets_enabled);
                minimap_enabled.set(defaults.minimap_enabled);
                color_swatches_enabled.set(defaults.color_swatches_enabled);
                local_history_enabled.set(defaults.local_history_enabled);
                explorer_hide_binaries.set(defaults.explorer_hide_binaries);
                persist_session_state(SessionSaveScope::SameWorkspace);
                toast_status.set(SharedString::from(
                    "Settings reset to defaults (Light Mode)",
                ));
            },
            close_settings,
        )
    };

    let open_settings_section: std::rc::Rc<dyn Fn(Option<SettingsCategory>)> =
        std::rc::Rc::new(move |target_section: Option<SettingsCategory>| {
            if let Some(section) = target_section {
                settings_category.set(section);
                settings_search_query.set(String::new());
            }
            if let Some(existing) = detached_settings.get() {
                existing.focus();
                return;
            }
            if settings_fallback_open.get_untracked() {
                if target_section.is_none() {
                    close_settings();
                }
                return;
            }

            settings_search_query.set(String::new());
            probe_settings_toolchain();

            let win = desktop_window()
                .id("settings")
                .kind(WindowKind::Normal)
                .parent("main")
                .default_position(WindowPosition::ParentCenter)
                .title("Ecclesia Editor : Settings".to_owned())
                .default_size(nsh_core::geometry::size(px(980.0), px(680.0)))
                .restore_bounds(true)
                .on_open_change(move |event: &OpenChange| {
                    if event.open {
                        refresh_open_window_icons();
                        let _ = refresh_open_window_privacy_shield();
                    } else {
                        let _ = detached_settings.try_with(|slot| *slot = None);
                        let _ = settings_open.try_set(false);
                        let _ = main_host_window.try_with(|w| w.focus());
                        if let Some(api) = editor_ref.api::<nsh_base::EditorApi>() {
                            api.focus();
                        }
                    }
                })
                .content(move || {
                    let mut win_attrs = WindowAttributes::default();
                    win_attrs.capture = Some(!prevent_screen_capture.get_untracked());
                    win_attrs.close_on_escape = Some(true);
                    nsh_core::element::desktop::current_window().set(win_attrs);
                    spawn(async move {
                        next_frame().await;
                        refresh_open_window_icons();
                        let _ = refresh_open_window_privacy_shield();
                    });
                    on_key_with(
                        "escape",
                        KeyOptions {
                            when: nsh_core::keymap::When::Always,
                            ..KeyOptions::default()
                        },
                        move |_| close_settings(),
                    );
                    view()
                        .flex_1()
                        .size_full()
                        .bg(move || theme().popover)
                        .child(wrap_with_cross_platform_ui_scale(
                            ui_zoom_pct,
                            ui_font_size_px,
                            build_settings_body(),
                        ))
                });

            match open_window(win) {
                Some(win_ref) => {
                    let _ = detached_settings.replace(Some(win_ref));
                    settings_fallback_open.set(false);
                    settings_open.set(true);
                }
                None => {
                    settings_fallback_open.set(true);
                    settings_open.set(true);
                }
            }
        });
    let open_settings_for_toggle = std::rc::Rc::clone(&open_settings_section);
    let _ = settings_toggle_handler.replace(Some(std::rc::Rc::new(move || {
        open_settings_for_toggle(None);
    })));

    // Native cross-platform desktop application menu (macOS menu bar + Windows/Linux OS menu).
    let open_about_app_menu = std::rc::Rc::clone(&open_settings_section);
    let open_about_help_menu = std::rc::Rc::clone(&open_settings_section);
    effect(move || {
        let active_id = active_tab_id.get();
        let (has_active_tab, can_close_active_tab, has_closed_tabs) = wb.with(|w| {
            let active_tab = active_id.and_then(|id| w.tab_by_id(id));
            (
                active_tab.is_some(),
                active_tab.is_some_and(|t| !t.pinned),
                !w.closed_trash.is_empty(),
            )
        });
        let is_home_open = home_open.get();
        let is_panel_open = active_panel.get().is_some();
        let is_terminal_open = terminal_open.get();
        let is_word_wrap = word_wrap.get();
        let is_dark_mode = dark_mode.get();
        let is_privacy_active = prevent_screen_capture.get();

        let open_about_app = std::rc::Rc::clone(&open_about_app_menu);
        let open_about_help = std::rc::Rc::clone(&open_about_help_menu);

        let menus = vec![
            DesktopMenuItem::submenu(
                "Ecclesia Editor",
                [
                    DesktopMenuItem::role(MenuRole::About)
                        .label("About Ecclesia Editor")
                        .on_select(move || open_about_app(Some(SettingsCategory::About))),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Settings...")
                        .shortcut("mod+,")
                        .on_select(move || dispatch(CommandId::ToggleSettingsModal)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::role(MenuRole::Hide),
                    DesktopMenuItem::role(MenuRole::HideOthers),
                    DesktopMenuItem::role(MenuRole::ShowAll),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::role(MenuRole::Quit),
                ],
            ),
            DesktopMenuItem::submenu(
                "File",
                [
                    DesktopMenuItem::new("New Buffer Note")
                        .shortcut("mod+n")
                        .on_select(move || dispatch(CommandId::NewBufferNote)),
                    DesktopMenuItem::new("New Scratch File")
                        .on_select(move || dispatch(CommandId::NewScratchFile)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Open File...")
                        .shortcut("mod+o")
                        .on_select(move || dispatch(CommandId::OpenFileFromDisk)),
                    DesktopMenuItem::new("Open Folder...")
                        .on_select(move || dispatch(CommandId::OpenFolderFromDisk)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Save")
                        .shortcut("mod+s")
                        .disabled(!has_active_tab)
                        .on_select(move || dispatch(CommandId::SaveActiveFile)),
                    DesktopMenuItem::new("Save As...")
                        .shortcut("mod+shift+s")
                        .disabled(!has_active_tab)
                        .on_select(move || dispatch(CommandId::SaveFileAs)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Restore Closed Tab")
                        .shortcut("mod+shift+t")
                        .disabled(!has_closed_tabs)
                        .on_select(move || dispatch(CommandId::RestoreLastClosed)),
                    DesktopMenuItem::new("Close Tab")
                        .shortcut("mod+w")
                        .disabled(!can_close_active_tab)
                        .on_select(move || dispatch(CommandId::CloseActiveTab)),
                ],
            ),
            DesktopMenuItem::submenu(
                "Edit",
                [
                    DesktopMenuItem::role(MenuRole::Undo),
                    DesktopMenuItem::role(MenuRole::Redo),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::role(MenuRole::Cut),
                    DesktopMenuItem::role(MenuRole::Copy),
                    DesktopMenuItem::role(MenuRole::Paste),
                    DesktopMenuItem::role(MenuRole::SelectAll),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Find in File...")
                        .shortcut("mod+f")
                        .disabled(!has_active_tab)
                        .on_select(move || dispatch(CommandId::OpenFindInFile)),
                    DesktopMenuItem::new("Replace in File...")
                        .shortcut("mod+h")
                        .disabled(!has_active_tab)
                        .on_select(move || dispatch(CommandId::OpenReplaceInFile)),
                    DesktopMenuItem::new("Find & Replace in Workspace...")
                        .shortcut("mod+shift+r")
                        .on_select(move || dispatch(CommandId::OpenWorkspaceReplace)),
                    DesktopMenuItem::new("Quick Open File...")
                        .shortcut("alt+p")
                        .on_select(move || dispatch(CommandId::OpenFuzzyPickerFiles)),
                ],
            ),
            DesktopMenuItem::submenu(
                "View",
                [
                    DesktopMenuItem::new("Quick Commands...")
                        .shortcut("f2")
                        .on_select(move || dispatch(CommandId::ToggleQuickCommands)),
                    DesktopMenuItem::new("Start Page")
                        .shortcut("mod+shift+h")
                        .checked(is_home_open)
                        .on_select(move || dispatch(CommandId::ToggleStartPage)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Side Panel")
                        .shortcut("f4")
                        .checked(is_panel_open)
                        .on_select(move || dispatch(CommandId::ToggleSidePanel)),
                    DesktopMenuItem::new("Integrated Terminal")
                        .checked(is_terminal_open)
                        .on_select(move || dispatch(CommandId::ToggleTerminalDrawer)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Word Wrap")
                        .shortcut("alt+z")
                        .checked(is_word_wrap)
                        .on_select(move || dispatch(CommandId::ToggleWordWrap)),
                    DesktopMenuItem::new("Dark Appearance")
                        .checked(is_dark_mode)
                        .on_select(move || dispatch(CommandId::ToggleAppearance)),
                    DesktopMenuItem::new("Privacy Shield")
                        .checked(is_privacy_active)
                        .on_select(move || dispatch(CommandId::ToggleScreenCaptureProtection)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("Zoom In")
                        .shortcut("mod+=")
                        .on_select(move || dispatch(CommandId::TypstPreviewZoomIn)),
                    DesktopMenuItem::new("Zoom Out")
                        .shortcut("mod+-")
                        .on_select(move || dispatch(CommandId::TypstPreviewZoomOut)),
                    DesktopMenuItem::new("Reset Zoom")
                        .shortcut("mod+0")
                        .on_select(move || dispatch(CommandId::TypstPreviewZoomReset)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::role(MenuRole::ToggleFullScreen),
                ],
            ),
            DesktopMenuItem::submenu(
                "Window",
                [
                    DesktopMenuItem::role(MenuRole::Minimize),
                    DesktopMenuItem::role(MenuRole::Zoom),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::role(MenuRole::Close),
                ],
            ),
            DesktopMenuItem::submenu(
                "Help",
                [
                    DesktopMenuItem::new("Quick Commands & Shortcuts...")
                        .on_select(move || dispatch(CommandId::ToggleQuickCommands)),
                    DesktopMenuItem::separator(),
                    DesktopMenuItem::new("About Ecclesia Editor")
                        .on_select(move || open_about_help(Some(SettingsCategory::About))),
                ],
            ),
        ];

        set_application_menu(Some(menus));
    });

    // Document-aware formatting check: true when the user is actively typing inside a Markdown
    // or Typst document with no blocking modal open (`Ctrl+B` -> Bold, `Ctrl+Shift+H` -> Highlight).
    let is_doc_editor_focused = move || {
        if !editor_focused.get_untracked() {
            return false;
        }
        let lang = active_lang.get_untracked();
        let is_doc = lang.as_str() == "typst" || is_markdown_language(lang.as_str());
        if !is_doc {
            return false;
        }
        let any_modal = home_open.get_untracked()
            || hex_mode.get_untracked()
            || quick_open.get_untracked()
            || go_to_line_open.get_untracked()
            || settings_fallback_open.get_untracked()
            || datetime_modal_open.get_untracked()
            || summary_open.get_untracked()
            || ws_dialog_state.get_untracked() != WorkspaceDialogState::Closed
            || ws_popover_open.get_untracked()
            || tab_list_open.get_untracked()
            || break_mode.get_untracked()
            || fuzzy_picker.with_untracked(|f| f.open)
            || workspace_replace.with_untracked(|g| g.open)
            || context_menu.with_untracked(|m| m.open)
            || typst_assist.with_untracked(|a| a.open)
            || export_modal.with_untracked(|m| m.open)
            || matrix_modal.with_untracked(|m| m.open)
            || code_actions_state.with_untracked(|c| c.open)
            || comment_composer.with_untracked(|c| c.open)
            || rename_symbol_modal.with_untracked(|r| r.open)
            || references_popover.with_untracked(|r| r.open)
            || color_picker_state.with_untracked(|c| c.open)
            || presentation_state.with_untracked(|p| p.open)
            || split_diff_modal.with_untracked(|s| s.open)
            || timeline_modal.with_untracked(|t| t.open)
            || project_palette_modal.with_untracked(|p| p.open)
            || multibuffer_modal.with_untracked(|m| m.open)
            || peek_definition_state.with_untracked(|p| p.open)
            || tasks_modal.with_untracked(|t| t.open)
            || spell_quick_fix.with_untracked(|s| s.open)
            || active_asset_preview.with_untracked(Option::is_some);
        !any_modal
    };

    // Global default + Tinymist keyboard shortcuts (`KeyScope::App`, `When::Always`,
    // `OverFocused::Always`) plus reactive `Ctrl+K ...` chord engine.
    let cx_for_tab_idx = panel_cx;
    shortcuts::register_shell_shortcuts(
        shortcuts::ShortcutHandles {
            editor_ref,
            quick_open,
            go_to_line_open,
            context_menu,
            settings_open: settings_fallback_open,
            summary_open,
            ws_popover_open,
            break_mode,
            typst_assist,
            chord_pending,
            toast_status,
        },
        is_doc_editor_focused,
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
            if settings_open.get_untracked() || settings_fallback_open.get_untracked() {
                close_settings();
                return true;
            }
            if ws_dialog_state.get_untracked() != WorkspaceDialogState::Closed {
                close_ws_dialogs();
                return true;
            }
            if tab_list_open.get_untracked() {
                tab_list_open.set(false);
                return true;
            }
            if fuzzy_picker.with_untracked(|f| f.open) {
                fuzzy_picker.update(|f| f.open = false);
                return true;
            }
            if datetime_modal_open.get_untracked() {
                datetime_modal_open.set(false);
                return true;
            }
            if workspace_replace.with_untracked(|g| g.open) {
                workspace_replace.update(|g| g.open = false);
                return true;
            }
            if flash_state.with_untracked(|f| f.active) {
                flash_state.update(FlashJumpState::close);
                flash_query.set(String::new());
                return true;
            }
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
                hover_card.update(|h| {
                    h.open = false;
                    h.pinned = false;
                    h.pointer_inside = false;
                    h.resizing = false;
                    h.selecting_text = false;
                    h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
                });
                return true;
            }
            if snippet_session.with_untracked(Option::is_some) {
                snippet_session.set(None);
                return true;
            }
            if inline_diff_peek.with_untracked(|d| d.open) {
                inline_diff_peek.update(|d| d.open = false);
                return true;
            }
            if split_diff_modal.with_untracked(|s| s.open) {
                split_diff_modal.update(|s| s.open = false);
                return true;
            }
            if timeline_modal.with_untracked(|t| t.open) {
                timeline_modal.update(|t| t.open = false);
                return true;
            }
            if project_palette_modal.with_untracked(|p| p.open) {
                project_palette_modal.update(|p| p.open = false);
                return true;
            }
            if multibuffer_modal.with_untracked(|m| m.open) {
                multibuffer_modal.update(|m| m.open = false);
                return true;
            }
            if peek_definition_state.with_untracked(|p| p.open) {
                peek_definition_state.update(|p| p.open = false);
                return true;
            }
            if tasks_modal.with_untracked(|t| t.open) {
                tasks_modal.update(|t| t.open = false);
                return true;
            }
            if spell_quick_fix.with_untracked(|s| s.open) {
                spell_quick_fix.update(|s| s.open = false);
                return true;
            }
            if find_bar.with_untracked(|fb| fb.open) {
                find_bar.update(EditorFindBarState::close);
                return true;
            }
            false
        },
    );

    let copy_preview_selection = move || {
        let sel = preview_selection.with_untracked(|s| s.text.clone());
        if !sel.is_empty() {
            let chars = sel.chars().count();
            drop(set_clipboard_text(sel));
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

    // Allow `Ctrl+C` to copy selected text from the Typst preview ONLY when focus is outside
    // editable inputs/editor (`When::NotEditing`, `OverFocused::Never`). Using `OverFocused::Always`
    // here would sort after `nsh_base::editor`'s `on_key_with("mod+c")` and swallow editor Copy!
    on_key_with(
        "mod+c",
        KeyOptions {
            scope: KeyScope::App,
            when: nsh_core::keymap::When::NotEditing,
            repeat: false,
            pass_through: true,
            for_focus: false,
            over_focused: nsh_core::keymap::OverFocused::Never,
        },
        move |_| {
            let has_preview_sel = preview_selection.with_untracked(|s| !s.text.is_empty());
            if has_preview_sel {
                copy_preview_selection();
            }
        },
    );

    // NSH v0.9.0 `#4767` blurs focus whenever a mounted modal/popover subtree is removed from the
    // window (`blur_detached_focus`). Automatically restore keyboard focus to the active editor
    // whenever any modal/popover closes (whether via `×`, backdrop click, or `Enter` submit) so
    // the user can keep typing immediately without clicking back into the editor.
    let prev_overlay_open = std::cell::Cell::new(false);
    effect(move || {
        let any_overlay_open = quick_open.get()
            || go_to_line_open.get()
            || settings_fallback_open.get()
            || datetime_modal_open.get()
            || summary_open.get()
            || ws_dialog_state.get() != WorkspaceDialogState::Closed
            || ws_popover_open.get()
            || tab_list_open.get()
            || break_mode.get()
            || fuzzy_picker.with(|f| f.open)
            || workspace_replace.with(|g| g.open)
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
            || split_diff_modal.with(|s| s.open)
            || timeline_modal.with(|t| t.open)
            || project_palette_modal.with(|p| p.open)
            || multibuffer_modal.with(|m| m.open)
            || peek_definition_state.with(|p| p.open)
            || tasks_modal.with(|t| t.open)
            || spell_quick_fix.with(|s| s.open);
        let was_open = prev_overlay_open.replace(any_overlay_open);
        if was_open
            && !any_overlay_open
            && !home_open.get_untracked()
            && !hex_mode.get_untracked()
            && let Some(api) = editor_ref.api::<EditorApi>()
        {
            api.focus();
        }
    });

    // Reactive Markdown & Typst smart-key scope: ONLY active while the code editor itself has
    // keyboard focus, no modal/popover/completion popup is open, and a `.typ` or `.md` buffer is
    // active (or a SnippetSession is active). Because `on_key_with` bindings inside `effect(...)`
    // auto-dispose on re-run, input fields and code buffers keep 100% native editor shortcuts!
    effect(move || {
        let _rev = editor_focus_rev.get();
        let has_snippet =
            snippet_session.with(|s| s.as_ref().is_some_and(SnippetSession::is_active));
        let lang_now = active_lang.get();
        let is_typst_active = lang_now.as_str() == "typst";
        let is_markdown_active = !is_typst_active && is_markdown_language(lang_now.as_str());
        let is_doc_active = is_typst_active || is_markdown_active;
        let modal_open = home_open.get()
            || hex_mode.get()
            || quick_open.get()
            || go_to_line_open.get()
            || settings_fallback_open.get()
            || datetime_modal_open.get()
            || summary_open.get()
            || ws_dialog_state.get() != WorkspaceDialogState::Closed
            || ws_popover_open.get()
            || tab_list_open.get()
            || break_mode.get()
            || fuzzy_picker.with(|f| f.open)
            || workspace_replace.with(|g| g.open)
            || diagnostics_open.get()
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
            || split_diff_modal.with(|s| s.open)
            || timeline_modal.with(|t| t.open)
            || project_palette_modal.with(|p| p.open)
            || multibuffer_modal.with(|m| m.open)
            || peek_definition_state.with(|p| p.open)
            || tasks_modal.with(|t| t.open)
            || spell_quick_fix.with(|s| s.open)
            || active_asset_preview.with(Option::is_some);
        if !editor_focused.get() || modal_open || (!is_doc_active && !has_snippet) {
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

        // Intuitive Markdown and Typst single-chord document
        // shortcuts while editing Markdown or Typst:
        // - `Ctrl+B` Bold & `Ctrl+Shift+H` Highlight (via document-aware `shortcuts.rs`)
        // - `Ctrl+I` Italic, `Ctrl+U` Underline, `Ctrl+E` Inline Code, `Ctrl+M` Inline Math
        // - `Alt+S` & `Ctrl+Shift+U` Strikethrough
        // - `Alt+C` Task List Checkbox
        // - `Ctrl+Shift+]` / `Ctrl+Shift+[` Heading Level Up / Down (code files keep native Fold)
        if is_doc_active {
            on_key_with("mod+i", ed_key_opts, move |_| {
                dispatch(CommandId::TypstToggleItalic);
            });
            on_key_with("mod+u", ed_key_opts, move |_| {
                dispatch(CommandId::TypstToggleUnderline);
            });
            on_key_with("mod+e", ed_key_opts, move |_| {
                dispatch(CommandId::TypstToggleInlineCode);
            });
            on_key_with("ctrl+m", ed_key_opts, move |_| {
                dispatch(CommandId::TypstInsertMath);
            });
            on_key_with("alt+s", ed_key_opts, move |_| {
                dispatch(CommandId::TypstToggleStrike);
            });
            on_key_with("mod+shift+u", ed_key_opts, move |_| {
                dispatch(CommandId::TypstToggleStrike);
            });
            on_key_with("alt+c", ed_key_opts, move |_| {
                dispatch(CommandId::DocToggleTaskCheckbox);
            });
            on_key_with("mod+shift+]", ed_key_opts, move |_| {
                dispatch(CommandId::TypstHeadingUp);
            });
            on_key_with("mod+shift+[", ed_key_opts, move |_| {
                dispatch(CommandId::TypstHeadingDown);
            });
        }

        // Smart Typst `Tab`: 1) step active SnippetSession tabstops, 2) expand exact Typst snippet
        // trigger (`@a`, `FRAC`, `FIG`, etc. respecting math/markup scope), 3) smart list indent,
        // 4) fallback to native `EditorCommand::Indent`.
        on_key_with("tab", ed_key_opts, move |_| {
            let has_session = snippet_session
                .with_untracked(|s| s.as_ref().is_some_and(SnippetSession::is_active));
            if has_session {
                let mut next_ranges: Vec<(usize, usize)> = Vec::new();
                let mut still_active = false;
                snippet_session.update(|opt| {
                    if let Some(sess) = opt.as_mut() {
                        next_ranges = sess.next_tabstop_ranges();
                        still_active = sess.is_active();
                    }
                    if !still_active {
                        *opt = None;
                    }
                });
                if !next_ranges.is_empty()
                    && let Some(api) = editor_ref.api::<EditorApi>()
                {
                    let buf = api.value();
                    let sels: Vec<EditorSelection> = next_ranges
                        .into_iter()
                        .map(|(s_byte, e_byte)| {
                            let p_s = byte_offset_to_utf16_pos(&buf, s_byte);
                            let p_e = byte_offset_to_utf16_pos(&buf, e_byte);
                            EditorSelection::new(p_s, p_e)
                        })
                        .collect();
                    api.set_selections(sels);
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
                } else if is_markdown_language(active_lang.get_untracked().as_str()) {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        if let Some(plan) = handle_markdown_smart_tab(
                            &src,
                            EditPosition::new(pos.line, pos.column),
                            false,
                            &cfg,
                        ) {
                            apply_typst_edit_plan(plan, "Indented Markdown list item");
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
                let mut prev_ranges: Vec<(usize, usize)> = Vec::new();
                snippet_session.update(|opt| {
                    if let Some(sess) = opt.as_mut() {
                        prev_ranges = sess.prev_tabstop_ranges();
                    }
                });
                if !prev_ranges.is_empty()
                    && let Some(api) = editor_ref.api::<EditorApi>()
                {
                    let buf = api.value();
                    let sels: Vec<EditorSelection> = prev_ranges
                        .into_iter()
                        .map(|(s_byte, e_byte)| {
                            let p_s = byte_offset_to_utf16_pos(&buf, s_byte);
                            let p_e = byte_offset_to_utf16_pos(&buf, e_byte);
                            EditorSelection::new(p_s, p_e)
                        })
                        .collect();
                    api.set_selections(sels);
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
                } else if is_markdown_language(active_lang.get_untracked().as_str()) {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        let cfg = services.with(|s| s.user_settings.list_edit_config());
                        if let Some(plan) = handle_markdown_smart_tab(
                            &src,
                            EditPosition::new(pos.line, pos.column),
                            true,
                            &cfg,
                        ) {
                            apply_typst_edit_plan(plan, "Outdented Markdown list item");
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

            // Smart Typst `Enter`: list continuation/exit with native newline fallback (repeatable).
            on_key_with(
                "enter",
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
                            if let Some(plan) = handle_smart_enter(
                                &src,
                                EditPosition::new(pos.line, pos.column),
                                &cfg,
                            ) {
                                apply_typst_edit_plan(plan, "Continued Typst list");
                                return;
                            }
                        }
                        api.run(EditorCommand::Newline);
                    }
                },
            );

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
                        let clip_text = nsh_core::prelude::clipboard_text().await;
                        if !clip_text.is_empty()
                            && let Some(wrapped) =
                                format_url_paste_over_selection(&clip_text, &selected_now, false)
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
            let ed_repeat_opts = KeyOptions {
                repeat: true,
                ..ed_key_opts
            };
            on_key_with("alt+up", ed_repeat_opts, move |_| {
                move_line_and_renumber(EditorCommand::MoveLinesUp);
            });
            on_key_with("alt+down", ed_repeat_opts, move |_| {
                move_line_and_renumber(EditorCommand::MoveLinesDown);
            });
        } else if is_markdown_active {
            // Smart Markdown `Ctrl+Enter`: toggle task checkbox in place or insert aligned list
            // continuation line (fallback: native `EditorCommand::NewlineBelow`).
            on_key_with("ctrl+enter", ed_key_opts, move |_| {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    let sels = api.selections();
                    if sels.len() == 1 && sels[0].anchor == sels[0].head {
                        let pos = sels[0].head;
                        let src = api.value();
                        if let Some(plan) = handle_markdown_smart_ctrl_enter(
                            &src,
                            EditPosition::new(pos.line, pos.column),
                        ) {
                            apply_typst_edit_plan(plan, "Toggled Markdown task / continuation");
                            return;
                        }
                    }
                    api.run(EditorCommand::NewlineBelow);
                }
            });

            // Smart Markdown `Enter`: list/task/blockquote continuation or clean exit on empty marker.
            on_key_with(
                "enter",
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
                            if let Some(plan) = handle_markdown_smart_enter(
                                &src,
                                EditPosition::new(pos.line, pos.column),
                            ) {
                                apply_typst_edit_plan(plan, "Continued Markdown list");
                                return;
                            }
                        }
                        api.run(EditorCommand::Newline);
                    }
                },
            );

            // Smart Markdown `Backspace`: strip empty list/task/blockquote prefix cleanly.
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
                            if let Some(plan) = handle_markdown_smart_backspace(
                                &src,
                                EditPosition::new(pos.line, pos.column),
                            ) {
                                apply_typst_edit_plan(plan, "Removed Markdown list marker");
                                return;
                            }
                        }
                        api.run(EditorCommand::DeleteBackward);
                    }
                },
            );

            // Smart `Ctrl+V` in Markdown: clipboard image -> `![image](...)`, URL over selection ->
            // `[selection](url)`, otherwise native `EditorCommand::Paste`.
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
                        let clip_text = nsh_core::prelude::clipboard_text().await;
                        if !clip_text.is_empty()
                            && let Some(wrapped) =
                                format_markdown_url_paste_over_selection(&clip_text, &selected_now)
                        {
                            insert_snippet_at_caret(wrapped, "Wrapped selection in Markdown link");
                            return;
                        }
                    }
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.run(EditorCommand::Paste);
                    }
                });
            });

            // Post-Move-Line Ordered List Renumbering (`Alt+Up` / `Alt+Down`) in Markdown.
            let move_md_line_and_renumber = move |cmd: EditorCommand| {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.run(cmd);
                    let updated = api.value();
                    let cur_line = api.selections().last().map_or(0, |s| s.head.line);
                    if auto_renumber_lists.get_untracked() {
                        let edits = renumber_markdown_ordered_lists(&updated, cur_line);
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
                                "Moved line & renumbered Markdown list",
                            );
                            return;
                        }
                    }
                    on_editor_text_changed(updated, "Moved line");
                }
            };
            let ed_repeat_opts = KeyOptions {
                repeat: true,
                ..ed_key_opts
            };
            on_key_with("alt+up", ed_repeat_opts, move |_| {
                move_md_line_and_renumber(EditorCommand::MoveLinesUp);
            });
            on_key_with("alt+down", ed_repeat_opts, move |_| {
                move_md_line_and_renumber(EditorCommand::MoveLinesDown);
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
            if has_explicit_cli_target {
                persist_session_state(SessionSaveScope::SameWorkspace);
            }
        }
    } else if !resumed_preview_tab_ids.is_empty() {
        // Restore every open preview tab remembered from before close.
        for (tid, title, kind) in &resumed_preview_tab_ids {
            preview_area.update(|p| {
                p.open_or_focus(*tid, title.clone(), *kind);
                if restored_html_mode && *kind == PreviewKind::Typst {
                    p.typst_states.entry(*tid).or_default().html_preview_mode = true;
                }
            });
        }
        if restored_html_mode {
            typst_live.update(|st| st.html_preview_mode = true);
        }
        if restored_active_preview {
            open_preview_for_active_tab();
        } else if let Some((first_tid, _, _)) = resumed_preview_tab_ids.last() {
            select_preview_tab(*first_tid);
        }
    }

    // Restore the saved caret line & column on the first painted frame when resuming a document.
    if resumed_document.is_some() && (resumed_cursor.0 > 0 || resumed_cursor.1 > 0) {
        let (target_line, target_col) = resumed_cursor;
        spawn(async move {
            next_frame().await;
            let (clamped_line, clamped_col) = buffer_text.with_untracked(|txt| {
                let lines: Vec<&str> = txt.lines().collect();
                let line_count = lines.len().max(1);
                let line = (target_line as usize).min(line_count.saturating_sub(1));
                let line_len = lines.get(line).map_or(0, |s| s.chars().count());
                let col = (target_col as usize).min(line_len);
                (line as u32, col as u32)
            });
            if let Some(api) = editor_ref.api::<EditorApi>() {
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                    clamped_line,
                    clamped_col,
                ))]);
            }
        });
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

    // Strict Single-Active-Workspace Hibernation Coordinator:
    // Whenever `active_workspace` changes (via dropdown, sidebar, Start Page, Tab List, rule
    // routing, new/delete workspace, session restore, or MRU jump), immediately suspend and tear
    // down 100% of background activity, processes, watches, compiler worlds, RGBA preview buffers,
    // pop-out/speaker timers, and debounced queries for every non-active workspace (0 activity).
    let prev_active_workspace = signal(wb.with_untracked(|w| w.active_workspace));
    effect(move || {
        let cur_ws = wb.with(|w| w.active_workspace);
        let prev_ws = prev_active_workspace.get_untracked();
        if cur_ws == prev_ws {
            return;
        }
        prev_active_workspace.set(cur_ws);

        let (active_tab_ids, active_raw_ids, active_has_typst) = wb.with_untracked(|w| {
            let ids = w.active_workspace_tab_ids();
            let raw: HashSet<u64> = ids.iter().map(|t| t.0).collect();
            (ids, raw, w.active_workspace_has_typst())
        });

        // 1. Purge all queued background tasks belonging to hibernated workspaces.
        inproc_pending.update(|map| map.retain(|tid, _| active_tab_ids.contains(tid)));
        inproc_zoom_pending.update(|slot| {
            if slot
                .as_ref()
                .is_some_and(|(tid, ..)| !active_tab_ids.contains(tid))
            {
                *slot = None;
            }
        });
        text_layer_loading_tabs.update(|set| set.retain(|raw| active_raw_ids.contains(raw)));

        // 2. Cancel all pending debounced timers, LSP decoration queries, and git diff workers
        //    spawned under the previous workspace.
        inproc_hidpi_seq.update(|s| *s = s.wrapping_add(1));
        analysis_seq.update(|s| *s = s.wrapping_add(1));
        lsp_decor_seq.update(|s| *s = s.wrapping_add(1));
        git_hunk_job_seq.update(|s| *s = s.wrapping_add(1));

        // 3. Stop detached Pop-Out Preview, Presentation/Speaker 1 Hz timer, and transient popups.
        presentation_state.update(PresentationState::stop);
        preview_popout_open.set(false);
        hover_card.update(|h| {
            h.open = false;
            h.pinned = false;
            h.pointer_inside = false;
            h.resizing = false;
            h.selecting_text = false;
            h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
        });
        signature_help_state.update(|s| s.open = false);
        typst_assist.update(|a| {
            a.open = false;
            a.package_ctx = None;
        });
        code_actions_state.update(|c| c.open = false);
        color_picker_state.update(|c| c.open = false);
        context_menu.update(|m| m.open = false);
        active_asset_preview.set(None);

        if !active_has_typst {
            if !lsp_inlay_hints.with_untracked(Vec::is_empty) {
                lsp_inlay_hints.set(Vec::new());
            }
            if !lsp_semantic_tokens.with_untracked(Vec::is_empty) {
                lsp_semantic_tokens.set(Vec::new());
            }
            if !lsp_folding_ranges.with_untracked(Vec::is_empty) {
                lsp_folding_ranges.set(Vec::new());
            }
        }

        // 4. Terminate every backend subprocess, watch thread, SyncTeX socket, in-process Typst
        //    compiler world, and idle Tinymist LSP server belonging to hibernated workspaces.
        let report = services.with_mut(|mut s| {
            s.hibernate_inactive_workspace_resources(&active_raw_ids, active_has_typst)
        });

        // 5. Suspend old workspace preview descriptors (dropping 100% of their RGBA buffers) and
        //    restore lightweight preview descriptors belonging to `cur_ws`, if any.
        let mut restored_preview_id = None;
        preview_area.update(|p| {
            restored_preview_id = p.switch_workspace(prev_ws, cur_ws, &active_tab_ids);
        });
        if let Some(tid) = restored_preview_id {
            select_preview_tab(tid);
        } else {
            typst_live.update(|st| {
                st.pages.clear();
                st.text_layers.clear();
                st.html_source.clear();
                st.html_preview_markdown.clear();
                st.watch_active = false;
                st.in_process_active = false;
                st.compiling = false;
                if report.stopped_tinymist_lsp {
                    st.tinymist_pid = None;
                }
            });
        }
    });

    // Track tab navigation history (`Alt+Left` / `Alt+Right`), lazily register Pygments lexers,
    // and auto-focus any matching preview tab in the right-side Tabbed Preview Area (0ms cached!).
    let prev_active_tab = signal(active_tab_id.get_untracked());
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
            current_cursor_line.set(1);
            current_cursor_col.set(0);
            context_menu.update(|m| m.open = false);
            begin_select_anchor.set(None);
            snippet_session.set(None);
            hover_card.update(|h| {
                h.open = false;
                h.pinned = false;
                h.pointer_inside = false;
                h.resizing = false;
                h.selecting_text = false;
                h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
            });
            code_actions_state.update(|c| c.open = false);
            active_asset_preview.set(None);
            refresh_review_and_snapshots();
            persist_session_state(SessionSaveScope::SameWorkspace);
            if let Some(tid) = current_tab
                && preview_area.with_untracked(|p| p.has_tab(tid))
            {
                select_preview_tab(tid);
            }
        }
        let lang = active_lang.get();
        ensure_pygments_highlighter(lang.as_str());
    });

    // Keep saved session state ("remember last state") continuously synchronized across sidebar,
    // zoom, dark mode, preview tabs, font size, terminal/hex/start-page toggles, and file renames.
    let session_effect_ready = signal(false);
    effect(move || {
        let _rev = workspace_root_rev.get();
        let _panel = active_panel.get();
        let _zoom = typst_zoom.get();
        let _pdark = typst_preview_dark.get();
        let bg_theme_now = typst_preview_bg_theme.get();
        services.with_mut(|mut s| {
            if s.user_settings.typst_preview_bg_theme != bg_theme_now.id() {
                s.save_typst_preview_bg_theme(bg_theme_now.id());
            }
        });
        let _font = editor_target_font_pt.get();
        let _md = md_mode.get();
        let _term = terminal_open.get();
        let _hex = hex_mode.get();
        let _home = home_open.get();
        let _preview_tabs_count = preview_area.with(|p| (p.tabs.len(), p.active_source_id));
        let _html_mode = typst_live.with(|s| s.html_preview_mode);
        let _tab_count = wb.with(|w| w.tabs.len());
        if session_effect_ready.get_untracked() {
            persist_session_state_debounced();
        } else {
            session_effect_ready.set(true);
            // Seed the close-flush snapshot immediately with initial state without forcing an early write.
            let target_path = session_file_sig.get_untracked();
            update_close_flush_snapshot(target_path.as_ref(), &last_session_state.get_untracked());
        }
    });

    let handle_context_menu_action = move |action: ContextMenuAction| {
        let selected_snap = context_menu.with_untracked(|m| m.selected_text.clone());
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
            ContextMenuAction::BeginEndSelect => {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.focus();
                    let cur = api.selections().last().map(|s| s.head).unwrap_or_default();
                    if let Some(anchor) = begin_select_anchor.get_untracked() {
                        begin_select_anchor.set(None);
                        api.set_selections(vec![EditorSelection::new(anchor, cur)]);
                        let sel = api.selected_text();
                        selected_text_sig.set(sel.clone());
                        let summary = format_selection_count_summary("Selected", &sel);
                        toast_status.set(SharedString::from(summary));
                    } else {
                        begin_select_anchor.set(Some(cur));
                        toast_status.set(SharedString::from(format!(
                            "Begin Select anchor set at Ln {}:{} (use Begin/End Select again to finish)",
                            cur.line.saturating_add(1),
                            cur.column.saturating_add(1)
                        )));
                    }
                }
            }
            ContextMenuAction::CopyTrimmedSelection => {
                let text = if !selected_snap.is_empty() {
                    selected_snap
                } else {
                    editor_ref
                        .api::<EditorApi>()
                        .map(|api| api.selected_text())
                        .unwrap_or_default()
                };
                if !text.is_empty() {
                    let trimmed = trim_and_dedent_selection(&text);
                    drop(set_clipboard_text(trimmed));
                    toast_status.set(SharedString::from("Copied trimmed selection"));
                }
            }
            ContextMenuAction::CopyWithSyntaxHighlighting => {
                let text = if !selected_snap.is_empty() {
                    selected_snap
                } else {
                    buffer_text.get_untracked()
                };
                if !text.is_empty() {
                    let lang = active_lang.get_untracked();
                    let style = if dark_mode.get_untracked() {
                        "monokai"
                    } else {
                        "default"
                    };
                    let html = export_highlighted(&text, lang.as_str(), "html", style)
                        .unwrap_or_else(|| text.clone());
                    let bytes = html.len();
                    drop(set_clipboard_text(html));
                    toast_status.set(SharedString::from(format!(
                        "Copied syntax-highlighted HTML ({bytes} bytes)"
                    )));
                }
            }
            ContextMenuAction::CountSelectedWords => {
                let (scope, target) = if !selected_snap.is_empty() {
                    ("Selection", selected_snap)
                } else {
                    ("Document", buffer_text.get_untracked())
                };
                let summary = format_selection_count_summary(scope, &target);
                dispatch(CommandId::ToggleWordCountSummary);
                toast_status.set(SharedString::from(summary));
            }
            ContextMenuAction::OpenSelectedFile => {
                let candidate = if !selected_snap.trim().is_empty() {
                    selected_snap.trim().to_owned()
                } else if let Some(api) = editor_ref.api::<EditorApi>() {
                    let src = api.value();
                    let pos = api.selections().last().map(|s| s.head).unwrap_or_default();
                    let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
                    extract_word_around_byte(&src, byte_off)
                } else {
                    String::new()
                };
                let active_dir = wb.with_untracked(|w| {
                    w.active_tab().and_then(|t| match &t.kind {
                        TabKind::File { path: Some(p) } => std::path::Path::new(p)
                            .parent()
                            .map(std::path::Path::to_path_buf),
                        _ => None,
                    })
                });
                let ws_root = services.with(|s| s.workspace_root.clone());
                if let Some(resolved) =
                    resolve_selected_file_path(&candidate, active_dir.as_deref(), &ws_root)
                {
                    let name = resolved
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_owned();
                    let _ = open_local_path(resolved);
                    toast_status.set(SharedString::from(format!("Opened {name}")));
                } else {
                    dispatch(CommandId::OpenFileFromDisk);
                }
            }
            ContextMenuAction::BlockUncomment => {
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    api.focus();
                    let src = api.value();
                    let sel_opt = api.selections().last().copied();
                    let mut unwrapped = false;
                    if let Some(sel) = sel_opt {
                        let (s_pos, e_pos) = if (sel.anchor.line, sel.anchor.column)
                            <= (sel.head.line, sel.head.column)
                        {
                            (sel.anchor, sel.head)
                        } else {
                            (sel.head, sel.anchor)
                        };
                        let start_b = utf16_pos_to_byte_offset(&src, s_pos.line, s_pos.column);
                        let end_b = utf16_pos_to_byte_offset(&src, e_pos.line, e_pos.column);
                        if end_b > start_b
                            && let Some(slice) = src.get(start_b..end_b)
                            && let Some(clean) = uncomment_block_text(slice)
                        {
                            let mut next = String::with_capacity(src.len());
                            next.push_str(&src[..start_b]);
                            next.push_str(&clean);
                            next.push_str(&src[end_b..]);
                            api.set_value(next.clone());
                            on_editor_text_changed(next, "Block uncommented");
                            unwrapped = true;
                        }
                    }
                    if !unwrapped {
                        api.run(EditorCommand::ToggleBlockComment);
                        let updated = api.value();
                        if updated != buffer_text.get_untracked() {
                            on_editor_text_changed(updated, "Block uncommented");
                        }
                    }
                }
            }
            ContextMenuAction::FindSelectionInFile => {
                let query = selected_snap.trim().to_owned();
                if !query.is_empty() {
                    find_query.set(query);
                    active_panel.set(Some(SidePanel::Search));
                    toast_status.set(SharedString::from("Finding selected text in file"));
                }
            }
            ContextMenuAction::SearchSelectionInProject => {
                let query = selected_snap.trim().to_owned();
                if !query.is_empty() {
                    open_fuzzy_picker(FuzzyPickerTab::Grep);
                    fuzzy_picker_query.set(query);
                    toast_status.set(SharedString::from("Searching selected text in project"));
                }
            }
            ContextMenuAction::SurroundWith(delim) => {
                let label = match delim {
                    '(' => "Surrounded selection with (...)",
                    '"' => "Surrounded selection with \"...\"",
                    '`' => "Surrounded selection with `...`",
                    '[' => "Surrounded selection with [...]",
                    '{' => "Surrounded selection with {...}",
                    _ => "Surrounded selection",
                };
                surround_selection_with(delim, label);
            }
            ContextMenuAction::StyleTokenSlot(slot_num) => {
                let slot = match slot_num {
                    1 => StyleSlot::One,
                    2 => StyleSlot::Two,
                    3 => StyleSlot::Three,
                    4 => StyleSlot::Four,
                    _ => StyleSlot::Five,
                };
                let token = if !selected_snap.trim().is_empty() {
                    selected_snap.trim().to_owned()
                } else if let Some(api) = editor_ref.api::<EditorApi>() {
                    let src = api.value();
                    let pos = api.selections().last().map(|s| s.head).unwrap_or_default();
                    let byte_off = utf16_pos_to_byte_offset(&src, pos.line, pos.column);
                    extract_word_around_byte(&src, byte_off)
                } else {
                    String::new()
                };
                if !token.is_empty() {
                    services.with_mut(|mut s| {
                        s.style_tokens.mark_slot(
                            slot,
                            token.clone(),
                            CaseSensitivity::Insensitive,
                            WordBoundary::Any,
                        );
                    });
                    style_token_rev.update(|r| *r = r.wrapping_add(1));
                    toast_status.set(SharedString::from(format!(
                        "Styled all occurrences of \"{token}\" (Style {slot_num})"
                    )));
                }
            }
            ContextMenuAction::StyleOneTokenSlot(slot_num) => {
                let slot = match slot_num {
                    1 => StyleSlot::One,
                    2 => StyleSlot::Two,
                    3 => StyleSlot::Three,
                    4 => StyleSlot::Four,
                    _ => StyleSlot::Five,
                };
                if let Some(api) = editor_ref.api::<EditorApi>() {
                    let src = api.value();
                    let sel = api
                        .selections()
                        .last()
                        .copied()
                        .unwrap_or_else(|| EditorSelection::caret(EditorPosition::default()));
                    let (s_pos, e_pos) = if (sel.anchor.line, sel.anchor.column)
                        <= (sel.head.line, sel.head.column)
                    {
                        (sel.anchor, sel.head)
                    } else {
                        (sel.head, sel.anchor)
                    };
                    let mut start_b = utf16_pos_to_byte_offset(&src, s_pos.line, s_pos.column);
                    let mut end_b = utf16_pos_to_byte_offset(&src, e_pos.line, e_pos.column);
                    if end_b <= start_b {
                        let (ws, we) = typst_word_bounds_around_byte(&src, start_b);
                        start_b = ws;
                        end_b = we;
                    }
                    if end_b > start_b {
                        let token = src.get(start_b..end_b).unwrap_or("").trim().to_owned();
                        services.with_mut(|mut s| {
                            s.style_tokens.mark_single_span(slot, start_b, end_b);
                        });
                        style_token_rev.update(|r| *r = r.wrapping_add(1));
                        toast_status.set(SharedString::from(format!(
                            "Styled single token \"{token}\" (Style {slot_num})"
                        )));
                    }
                }
            }
            ContextMenuAction::ClearStyleTokenSlot(slot_num) => {
                let slot = match slot_num {
                    1 => StyleSlot::One,
                    2 => StyleSlot::Two,
                    3 => StyleSlot::Three,
                    4 => StyleSlot::Four,
                    _ => StyleSlot::Five,
                };
                services.with_mut(|mut s| s.style_tokens.clear_slot(slot));
                style_token_rev.update(|r| *r = r.wrapping_add(1));
                toast_status.set(SharedString::from(format!(
                    "Cleared Style {slot_num} highlights"
                )));
            }
            ContextMenuAction::ClearAllStyleTokens => {
                services.with_mut(|mut s| s.style_tokens.clear_all());
                style_token_rev.update(|r| *r = r.wrapping_add(1));
                toast_status.set(SharedString::from("Cleared all Style Token highlights"));
            }
            ContextMenuAction::SearchSelectionOnWeb => {
                let query = selected_snap.trim().to_owned();
                if query.is_empty() {
                    return;
                }
                if offline_mode.get_untracked() {
                    toast_status.set(SharedString::from(
                        "Web search blocked: Air-Gapped Offline Mode is active",
                    ));
                    return;
                }
                let encoded = url_encode(&query);
                let url = format!("https://duckduckgo.com/?q={encoded}");
                on_open_external_url(url);
            }
        }
    };

    let services_for_term = services;
    let services_for_leader = services;
    let cx_for_tabs = panel_cx;
    let cx_for_subrow = panel_cx;
    let cx_for_tab_menu = panel_cx;
    let cx_for_ws_pop = panel_cx;
    let tab_rename_target: Signal<Option<workbench::TabId>> = signal(None);
    let tab_rename_input: Signal<String> = signal(String::new());

    let commit_tab_rename = move |tid: workbench::TabId| {
        let raw_name = tab_rename_input.get_untracked();
        let tab_info =
            wb.with_untracked(|w| w.tab_by_id(tid).map(|t| (t.kind.clone(), t.title.clone())));
        let Some((kind, old_title)) = tab_info else {
            tab_rename_target.set(None);
            return;
        };
        match kind {
            TabKind::File {
                path: Some(path_str),
            } => {
                let old_path = PathBuf::from(&path_str);
                match rename::rename_disk_entry(&old_path, &raw_name, services) {
                    Ok(rename::DiskRenameOutcome::Unchanged) => {
                        tab_rename_target.set(None);
                    }
                    Ok(rename::DiskRenameOutcome::Renamed {
                        new_path,
                        new_name,
                        updated_imports,
                    }) => {
                        let updated_tabs = rename::sync_renamed_disk_path_in_workbench(
                            wb, &old_path, &new_path, &new_name,
                        );
                        for upd in &updated_tabs {
                            preview_area.update(|pa| pa.rename_tab(upd.tab_id, &upd.new_title));
                            if active_tab_id.get_untracked() == Some(upd.tab_id) {
                                active_lang.set(SharedString::from(upd.new_language.clone()));
                            }
                        }
                        let mut updated_pin = None;
                        services.with_mut(|mut s| {
                            if s.pinned_main.as_deref() == Some(old_path.as_path()) {
                                s.pinned_main = Some(new_path.clone());
                                updated_pin = Some(s.relative_display_path(&new_path));
                            }
                        });
                        if let Some(rel) = updated_pin {
                            typst_pinned_main.set(Some(rel));
                        }
                        tab_rename_target.set(None);
                        workspace_root_rev.update(|r| *r += 1);
                        persist_session_state(SessionSaveScope::SameWorkspace);
                        let msg = if updated_imports > 0 {
                            format!(
                                "Renamed to {new_name} (updated {updated_imports} import file(s) via Tinymist)"
                            )
                        } else {
                            format!("Renamed to {new_name}")
                        };
                        toast_status.set(SharedString::from(msg));
                    }
                    Err(err) => {
                        toast_status.set(SharedString::from(err));
                    }
                }
            }
            TabKind::BufferNote { note_id, .. } => {
                let clean = match rename::validate_note_title(&raw_name) {
                    Ok(v) => v,
                    Err(err) => {
                        toast_status.set(SharedString::from(err));
                        return;
                    }
                };
                if clean == old_title {
                    tab_rename_target.set(None);
                    return;
                }
                match services.with_mut(|mut s| s.rename_persistent_note(&note_id, &clean)) {
                    Ok(updated) => {
                        let matched =
                            rename::sync_renamed_note_in_workbench(wb, &note_id, &updated.title);
                        for mtid in matched {
                            preview_area.update(|pa| pa.rename_tab(mtid, &updated.title));
                        }
                        tab_rename_target.set(None);
                        notes_revision.update(|r| *r += 1);
                        persist_session_state(SessionSaveScope::SameWorkspace);
                        toast_status.set(SharedString::from(format!(
                            "Renamed scratch note to {}",
                            updated.title
                        )));
                    }
                    Err(err) => {
                        toast_status.set(SharedString::from(err));
                    }
                }
            }
            _ => {
                let clean = match rename::validate_note_title(&raw_name) {
                    Ok(v) => v,
                    Err(err) => {
                        toast_status.set(SharedString::from(err));
                        return;
                    }
                };
                if clean == old_title {
                    tab_rename_target.set(None);
                    return;
                }
                let mut next_lang = None;
                wb.update(|w| {
                    if let Some(tab) = w.tabs.iter_mut().find(|t| t.id == tid) {
                        tab.title = clean.clone();
                        let detected = ecclesia_editor::detect_language(Some(&clean), &tab.content)
                            .unwrap_or("text")
                            .to_owned();
                        if detected != tab.language {
                            tab.language = detected.clone();
                            next_lang = Some(detected);
                        }
                    }
                });
                if let Some(lang) = next_lang {
                    ensure_pygments_highlighter(&lang);
                    if active_tab_id.get_untracked() == Some(tid) {
                        active_lang.set(SharedString::from(lang));
                    }
                }
                preview_area.update(|pa| pa.rename_tab(tid, &clean));
                tab_rename_target.set(None);
                toast_status.set(SharedString::from(format!("Renamed tab to {clean}")));
            }
        }
    };

    let handle_file_tab_menu_action = move |action: tab_context_menu::FileTabMenuAction| {
        use tab_context_menu::{FileTabMenuAction, reveal_path_in_os_file_manager};
        match action {
            FileTabMenuAction::Save(tid) => {
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_menu, tid);
                dispatch(CommandId::SaveActiveFile);
            }
            FileTabMenuAction::SaveAs(tid) => {
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_menu, tid);
                dispatch(CommandId::SaveFileAs);
            }
            FileTabMenuAction::DiscardChanges(tid) => {
                let reloaded = wb.with_untracked(|w| {
                    w.tab_by_id(tid).and_then(|t| match &t.kind {
                        TabKind::File { path: Some(p) } => std::fs::read_to_string(p).ok(),
                        _ => None,
                    })
                });
                wb.update(|w| {
                    if let Some(tab) = w.tabs.iter_mut().find(|t| t.id == tid) {
                        if let Some(disk_text) = reloaded {
                            tab.content = disk_text;
                        }
                        tab.dirty = false;
                    }
                });
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_menu, tid);
                toast_status.set(SharedString::from("Discarded unsaved changes"));
            }
            FileTabMenuAction::Rename(tid) => {
                if let Some(title) =
                    wb.with_untracked(|w| w.tab_by_id(tid).map(|t| t.title.clone()))
                {
                    tab_rename_input.set(title);
                    tab_rename_target.set(Some(tid));
                }
            }
            FileTabMenuAction::Properties(tid) => {
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_menu, tid);
                summary_open.set(true);
            }
            FileTabMenuAction::ShowInFolder(tid) => {
                let target = wb.with_untracked(|w| {
                    w.tab_by_id(tid).and_then(|t| match &t.kind {
                        TabKind::File { path: Some(p) } => Some(std::path::PathBuf::from(p)),
                        TabKind::DirectoryBuffer { dir_path } => {
                            Some(std::path::PathBuf::from(dir_path))
                        }
                        _ => None,
                    })
                });
                if let Some(path) = target {
                    if reveal_path_in_os_file_manager(&path) {
                        toast_status.set(SharedString::from(format!(
                            "Revealed in File Explorer: {}",
                            path.display()
                        )));
                    } else {
                        toast_status.set(SharedString::from("File does not exist on disk yet"));
                    }
                }
            }
            FileTabMenuAction::CopyFilePath(tid) => {
                let val = wb.with_untracked(|w| {
                    w.tab_by_id(tid).map(|t| match &t.kind {
                        TabKind::File { path: Some(p) } if !p.trim().is_empty() => p.clone(),
                        TabKind::DirectoryBuffer { dir_path } if !dir_path.trim().is_empty() => {
                            dir_path.clone()
                        }
                        _ => t.title.clone(),
                    })
                });
                if let Some(text_val) = val {
                    drop(set_clipboard_text(text_val.clone()));
                    toast_status.set(SharedString::from(format!("Copied path: {text_val}")));
                }
            }
            FileTabMenuAction::CopyFileName(tid) => {
                if let Some(title) =
                    wb.with_untracked(|w| w.tab_by_id(tid).map(|t| t.title.clone()))
                {
                    drop(set_clipboard_text(title.clone()));
                    toast_status.set(SharedString::from(format!("Copied file name: {title}")));
                }
            }
            FileTabMenuAction::OpenPreviewToSide(tid) => {
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_menu, tid);
                dispatch(CommandId::OpenPreviewToSide);
            }
            FileTabMenuAction::SetSplitLayout(tid, layout) => {
                home_open.set(false);
                activate_tab_in_context(&cx_for_tab_menu, tid);
                wb.update(|w| w.set_tile_layout(layout));
                toast_status.set(SharedString::from(format!("Layout: {}", layout.label())));
            }
            FileTabMenuAction::DuplicateTab(tid) => {
                home_open.set(false);
                let mut cloned = None;
                wb.update(|w| {
                    cloned = w.clone_tab(tid);
                });
                if cloned.is_some() {
                    sync_active_tab_into_signals(&cx_for_tab_menu);
                    toast_status.set(SharedString::from("Duplicated tab"));
                }
            }
            FileTabMenuAction::MoveToWorkspace(tid, target_ws) => {
                let ws_name = wb.with_untracked(|w| {
                    w.workspaces
                        .iter()
                        .find(|ws| ws.id == target_ws)
                        .map_or_else(|| "Workspace".to_owned(), |ws| ws.name.clone())
                });
                let mut moved = false;
                wb.update(|w| {
                    moved = w.move_tab_to_workspace(tid, target_ws);
                });
                if moved {
                    close_preview_tab(tid);
                    sync_active_tab_into_signals(&cx_for_tab_menu);
                    toast_status.set(SharedString::from(format!(
                        "Moved tab to workspace: {ws_name}"
                    )));
                }
            }
            FileTabMenuAction::MoveToNewWorkspace(tid) => {
                let mut created_ws = None;
                wb.update(|w| {
                    created_ws = w.move_tab_to_new_workspace(tid);
                });
                if let Some(new_ws) = created_ws {
                    home_open.set(false);
                    sync_active_tab_into_signals(&cx_for_tab_menu);
                    let name = wb.with_untracked(|w| {
                        w.workspaces
                            .iter()
                            .find(|ws| ws.id == new_ws)
                            .map_or_else(|| "New Workspace".to_owned(), |ws| ws.name.clone())
                    });
                    toast_status.set(SharedString::from(format!("Moved tab to {name}")));
                }
            }
            FileTabMenuAction::TogglePin(tid) => {
                wb.update(|w| w.toggle_pin(tid));
                let pinned_now = wb.with_untracked(|w| w.tab_by_id(tid).is_some_and(|t| t.pinned));
                toast_status.set(SharedString::from(if pinned_now {
                    "Pinned tab"
                } else {
                    "Unpinned tab"
                }));
            }
            FileTabMenuAction::SetTabColor(tid, color) => {
                wb.update(|w| w.set_tab_color(tid, color));
                toast_status.set(SharedString::from(match color {
                    Some(c) => format!("Tab color: {}", c.name()),
                    None => "Tab color: Default".to_owned(),
                }));
            }
            FileTabMenuAction::CloseTab(tid) => {
                if tab_rename_target.get_untracked() == Some(tid) {
                    tab_rename_target.set(None);
                }
                close_preview_tab(tid);
                wb.update(|w| {
                    w.close_tab(tid);
                });
                sync_active_tab_into_signals(&cx_for_tab_menu);
                persist_session_state(SessionSaveScope::SameWorkspace);
            }
            FileTabMenuAction::CloseOthers(tid) => {
                let mut closed = Vec::new();
                wb.update(|w| {
                    closed = w.close_other_tabs(tid);
                });
                for cid in &closed {
                    close_preview_tab(*cid);
                }
                home_open.set(false);
                sync_active_tab_into_signals(&cx_for_tab_menu);
                persist_session_state(SessionSaveScope::SameWorkspace);
                toast_status.set(SharedString::from(format!(
                    "Closed {} other tab(s)",
                    closed.len()
                )));
            }
            FileTabMenuAction::CloseToRight(tid) => {
                let mut closed = Vec::new();
                wb.update(|w| {
                    closed = w.close_tabs_to_right(tid);
                });
                for cid in &closed {
                    close_preview_tab(*cid);
                }
                sync_active_tab_into_signals(&cx_for_tab_menu);
                persist_session_state(SessionSaveScope::SameWorkspace);
                toast_status.set(SharedString::from(format!(
                    "Closed {} tab(s) to the right",
                    closed.len()
                )));
            }
            FileTabMenuAction::CloseToLeft(tid) => {
                let mut closed = Vec::new();
                wb.update(|w| {
                    closed = w.close_tabs_to_left(tid);
                });
                for cid in &closed {
                    close_preview_tab(*cid);
                }
                sync_active_tab_into_signals(&cx_for_tab_menu);
                persist_session_state(SessionSaveScope::SameWorkspace);
                toast_status.set(SharedString::from(format!(
                    "Closed {} tab(s) to the left",
                    closed.len()
                )));
            }
            FileTabMenuAction::CloseAll(tid) => {
                let ws_id = wb.with_untracked(|w| {
                    w.tab_by_id(tid)
                        .map_or(w.active_workspace, |t| t.workspace_id)
                });
                let mut closed = Vec::new();
                wb.update(|w| {
                    closed = w.close_all_unpinned_in_workspace(ws_id);
                });
                for cid in &closed {
                    close_preview_tab(*cid);
                }
                sync_active_tab_into_signals(&cx_for_tab_menu);
                persist_session_state(SessionSaveScope::SameWorkspace);
                toast_status.set(SharedString::from(format!(
                    "Closed {} tab(s)",
                    closed.len()
                )));
            }
            FileTabMenuAction::SaveTabGroupSnapshot => {
                dispatch(CommandId::SaveSessionSnapshot);
            }
            FileTabMenuAction::RestoreClosedTab => {
                dispatch(CommandId::RestoreLastClosed);
            }
        }
    };

    let shell_root = view()
        .test_id("ecclesia-workbench")
        .flex_1()
        .flex_col()
        .relative()
        .bg(move || theme().background)
        .on_layout(move |b: &Bounds<Points>| {
            root_viewport_size.set((b.size.width.0.max(320.0), b.size.height.0.max(240.0)));
        })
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
            } else if opened_files == 0 && opened_folder.is_none() && !e.links.is_empty() {
                // NSH v0.9.0 delivers web links dragged from a browser in `FileDropEvent.links`.
                let lang = active_lang.get_untracked();
                let formatted = e
                    .links
                    .iter()
                    .map(|url| {
                        let clean = url.trim();
                        if lang.as_str() == "typst" {
                            format!("#link(\"{}\")", clean.replace('"', "\\\""))
                        } else if lang.as_str() == "markdown" {
                            format!("[{clean}]({clean})")
                        } else {
                            clean.to_owned()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !formatted.is_empty() {
                    insert_snippet_at_caret(formatted, "Inserted dropped link");
                }
            }
        })
        .text_color(move || theme().foreground)
        // 1. Custom Frameless Title & O(1) Tab Bar
        // NOTE: Do NOT call `.pl()` / `.pr()` directly on `title_bar()` because `nsh_base::title_bar`
        // reserves native macOS traffic-light and Windows caption insets via its own horizontal padding.
        .child(
            title_bar()
                .h(move || {
                    px(metrics
                        .title_bar_height
                        .max(f32::from(tab_icon_size_px.get()) + 14.0))
                })
                .bg(move || theme().color("tab-bar").unwrap_or_else(|| theme().sidebar))
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .pl(px(8.0))
                        .pr(px(4.0))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        // Live Active App Icon Badge (reflects Settings -> Appearance selection instantly!)
                        .child(
                            view().window_drag(false).child(
                                button()
                                    .test_id("titlebar-app-icon-badge")
                                    .accessibility_label("Ecclesia Editor Application Icon")
                                    .tooltip(bar_tooltip("Ecclesia Editor | Click for Start Page"))
                                    .on_press(move || dispatch(CommandId::ToggleStartPage))
                                    .cursor(Cursor::Pointer)
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .active(|s| s.opacity(0.82))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(
                                        image(move || app_icon_style.get().data_uri())
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded(px(4.5))
                                            .object_fit(ResizeMode::Contain),
                                    ),
                            ),
                        )
                        // Home / Start Page button
                        .child(
                            view().window_drag(false).child(
                                button()
                                    .accessibility_label("Start Page")
                                    .tooltip(bar_tooltip("Toggle Start Page"))
                                    .selected(move || home_open.get())
                                    .on_press(move || dispatch(CommandId::ToggleStartPage))
                                    .cursor(Cursor::Pointer)
                                    .w(move || {
                                        px((f32::from(typst_icon_size_px.get()) + 10.0)
                                            .clamp(28.0, 36.0))
                                    })
                                    .h(move || {
                                        px((f32::from(typst_icon_size_px.get()) + 10.0)
                                            .clamp(28.0, 36.0))
                                    })
                                    .rounded(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .bg(move || {
                                        if home_open.get() {
                                            theme().background
                                        } else {
                                            theme()
                                                .color("tab-bar")
                                                .unwrap_or_else(|| theme().sidebar)
                                        }
                                    })
                                    .hover(|s| s.bg(move || theme().accent))
                                    .active(|s| s.opacity(0.82))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(rail_icon_view_themed(
                                        RailIcon::Home,
                                        move || rail_icon_pack.get(),
                                        move || sync_icons_with_theme.get(),
                                        move || family_idx.get(),
                                        move || {
                                            f32::from(typst_icon_size_px.get()).clamp(16.0, 26.0)
                                        },
                                        move || theme().foreground,
                                    )),
                            ),
                        )
                        // Workspace Switcher Button (vector / custom emoji icon)
                        .child(workspace_switcher_button(
                            wb,
                            ws_dialog_state,
                            typst_icon_size_px,
                            move || {
                                tab_list_open.set(false);
                                ws_dialog_state.update(|cur| {
                                    *cur = if *cur == WorkspaceDialogState::Switcher {
                                        WorkspaceDialogState::Closed
                                    } else {
                                        WorkspaceDialogState::Switcher
                                    };
                                });
                            },
                        ))
                        // Horizontally scrollable open-file Tab Strip: supports smooth vertical mouse
                        // wheel, horizontal tilt wheel, Shift+Wheel, touchpad swipe, auto-reveal of
                        // the active tab, and conditional `<` / `>` overflow arrows. Empty space to
                        // the right of open tabs remains draggable to move the window.
                        .child({
                            let tab_strip_layouts_for_tabs = Rc::clone(&tab_strip_layouts);
                            let scroll_tabs_by_dir = move |dir: i8| {
                                let sx = tab_strip_scroll_x.get_untracked();
                                let vw = tab_strip_viewport_w.get_untracked();
                                let cw = tab_strip_content_w.get_untracked();
                                let next_x = compute_tab_strip_step_target(sx, vw, cw, dir);
                                tab_strip_scroll_x.set(next_x);
                                tab_strip_scroll_ref.scroll_to(
                                    nsh_core::geometry::point(px(next_x), px(0.0)),
                                    smooth_scrolling.get_untracked(),
                                );
                            };
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .h_full()
                                .flex_row()
                                .items_center()
                                .gap(px(2.0))
                                .overflow_hidden()
                                .child(when(
                                    move || {
                                        compute_tab_strip_overflow(
                                            tab_strip_scroll_x.get(),
                                            tab_strip_viewport_w.get(),
                                            tab_strip_content_w.get(),
                                        )
                                        .0
                                    },
                                    move || {
                                        view().window_drag(false).flex_shrink(0.0).child(
                                            button()
                                                .test_id("titlebar-tab-strip-scroll-left")
                                                .accessibility_label("Scroll Open Tabs Left")
                                                .tooltip(bar_tooltip("Scroll Tabs Left"))
                                                .cursor(Cursor::Pointer)
                                                .on_press(move || scroll_tabs_by_dir(-1))
                                                .w(px(20.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .items_center()
                                                .justify_center()
                                                .hover(|s| s.bg(move || theme().accent))
                                                .active(|s| s.opacity(0.82))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .child(icon_view_tinted(
                                                    Icon::ChevronLeft,
                                                    13.0,
                                                    move || theme().muted_foreground,
                                                )),
                                        )
                                    },
                                ))
                                .child(
                                    scroll()
                                        .horizontal()
                                        .element_ref(&tab_strip_scroll_ref)
                                        .scrollbar(false)
                                        .smooth_wheel(move || smooth_scrolling.get())
                                        .fading_edge_length(move || {
                                            nsh_core::FadingEdge::both(px(18.0))
                                        })
                                        .test_id("titlebar-tab-strip")
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .h_full()
                                        .flex_row()
                                        .items_center()
                                        .on_layout(move |b: &Bounds<Points>| {
                                            let vw = b.size.width.0;
                                            if vw.is_finite()
                                                && (vw - tab_strip_viewport_w.get_untracked()).abs()
                                                    > 0.5
                                            {
                                                tab_strip_viewport_w.set(vw);
                                                let max_x = (tab_strip_content_w.get_untracked()
                                                    - vw)
                                                    .max(0.0);
                                                if tab_strip_scroll_x.get_untracked() > max_x {
                                                    tab_strip_scroll_x.set(max_x);
                                                }
                                            }
                                        })
                                        .on_scroll(move |e: &ScrollEvent| {
                                            let sx = e.offset.x.0.max(0.0);
                                            if (sx - tab_strip_scroll_x.get_untracked()).abs() > 0.5
                                            {
                                                tab_strip_scroll_x.set(sx);
                                            }
                                            let vw = e.size.width.0;
                                            if vw.is_finite()
                                                && vw > 0.0
                                                && (vw - tab_strip_viewport_w.get_untracked()).abs()
                                                    > 0.5
                                            {
                                                tab_strip_viewport_w.set(vw);
                                            }
                                            let cw = e.content_size.width.0;
                                            if cw.is_finite()
                                                && cw > 0.0
                                                && (cw - tab_strip_content_w.get_untracked()).abs()
                                                    > 0.5
                                            {
                                                tab_strip_content_w.set(cw);
                                            }
                                        })
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_1()
                                                .h_full()
                                                .flex_shrink(0.0)
                                                .on_layout(move |b: &Bounds<Points>| {
                                                    let cw = b.size.width.0;
                                                    if cw.is_finite()
                                                        && (cw
                                                            - tab_strip_content_w.get_untracked())
                                                        .abs()
                                                            > 0.5
                                                    {
                                                        tab_strip_content_w.set(cw);
                                                        let max_x = (cw
                                                            - tab_strip_viewport_w.get_untracked())
                                                        .max(0.0);
                                                        if tab_strip_scroll_x.get_untracked()
                                                            > max_x
                                                        {
                                                            tab_strip_scroll_x.set(max_x);
                                                        }
                                                    }
                                                })
                                                .child(each(
                                                    move || {
                                                        wb.with(|w| {
                                                            w.workspace_tabs(w.active_workspace)
                                                                .into_iter()
                                                                .cloned()
                                                                .collect::<Vec<_>>()
                                                        })
                                                    },
                                                    |t| t.id,
                                                    move |tab_sig, _idx| {
                                                        let tab_id = tab_sig.get_untracked().id;
                                                        let cx_click = cx_for_tabs;
                                                        let cx_close = cx_for_tabs;
                                                        let layouts_pill =
                                                            Rc::clone(&tab_strip_layouts_for_tabs);
                                                        let is_active = move || {
                                                            !home_open.get()
                                                                && wb.with(|w| {
                                                                    w.active_tab().map(|t| t.id)
                                                                        == Some(tab_id)
                                                                })
                                                        };
                                                        let is_renaming_tab = move || {
                                                            tab_rename_target.get() == Some(tab_id)
                                                        };
                                                        let pill = view()
                                                            .window_drag(false)
                                                            .flex_shrink(0.0)
                                                            .on_aux_click(move |ev: &AuxClickEvent| {
                                                                if ev.button == AuxClickButton::Middle
                                                                    && !tab_sig.get_untracked().pinned
                                                                {
                                                                    if tab_rename_target.get_untracked()
                                                                        == Some(tab_id)
                                                                    {
                                                                        tab_rename_target.set(None);
                                                                    }
                                                                    close_preview_tab(tab_id);
                                                                    cx_close.wb.update(|w| {
                                                                        w.close_tab(tab_id);
                                                                    });
                                                                    sync_active_tab_into_signals(
                                                                        &cx_close,
                                                                    );
                                                                    persist_session_state(
                                                                        SessionSaveScope::SameWorkspace,
                                                                    );
                                                                }
                                                            })
                                                            .h(move || {
                                                                px(metrics.tab_height.max(
                                                                    f32::from(
                                                                        tab_icon_size_px.get(),
                                                                    ) + 8.0,
                                                                ))
                                                            })
                                                            .flex_row()
                                                            .items_center()
                                                            .overflow_hidden()
                                                            .rounded(move || {
                                                                if wb.with(|w| {
                                                                    w.tab_style
                                                                        == TabVisualStyle::Pill
                                                                }) {
                                                                    theme().radius * 0.85
                                                                } else {
                                                                    px(4.0)
                                                                }
                                                            })
                                                            .border_curve(
                                                                nsh_core::element::BorderCurve::Continuous,
                                                            )
                                                            .bg(move || {
                                                                if is_active() || is_renaming_tab()
                                                                {
                                                                    theme().background
                                                                } else {
                                                                    theme()
                                                                        .color("tab-bar")
                                                                        .unwrap_or_else(|| {
                                                                            theme().sidebar
                                                                        })
                                                                }
                                                            })
                                                            .border_1()
                                                            .border_color(move || {
                                                                if is_renaming_tab() {
                                                                    theme().ring
                                                                } else if let Some(c) =
                                                                    tab_sig.get().tab_color
                                                                {
                                                                    tab_context_menu::stack_color_hsla(
                                                                        c,
                                                                    )
                                                                    .into()
                                                                } else if is_active() {
                                                                    theme().border
                                                                } else {
                                                                    AdaptiveColor::TRANSPARENT
                                                                }
                                                            })
                                                            .child(when(
                                                                is_renaming_tab,
                                                                move || {
                                                                    view()
                                                                        .test_id("tab-inline-rename")
                                                                        .h_full()
                                                                        .px(px(6.0))
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap(px(4.0))
                                                                        .child(
                                                                            input()
                                                                                .label("Rename tab")
                                                                                .value(move || {
                                                                                    tab_rename_input
                                                                                        .get()
                                                                                })
                                                                                .on_change(
                                                                                    move |v: &str| {
                                                                                        tab_rename_input
                                                                                            .set(
                                                                                                v.to_owned(),
                                                                                            );
                                                                                    },
                                                                                )
                                                                                .on_submit(
                                                                                    move |_: &str| {
                                                                                        commit_tab_rename(
                                                                                            tab_id,
                                                                                        );
                                                                                    },
                                                                                )
                                                                                .on_key_down(
                                                                                    move |ev: &KeyEvent| {
                                                                                        if ev.key
                                                                                            .as_str()
                                                                                            .eq_ignore_ascii_case(
                                                                                                "Escape",
                                                                                            )
                                                                                        {
                                                                                            tab_rename_target
                                                                                                .set(None);
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .placeholder(
                                                                                    "New name...",
                                                                                )
                                                                                .placeholder_color(
                                                                                    || {
                                                                                        color(
                                                                                            theme()
                                                                                                .muted_foreground,
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .caret_color(|| {
                                                                                    color(
                                                                                        theme()
                                                                                            .primary,
                                                                                    )
                                                                                })
                                                                                .auto_correct(false)
                                                                                .auto_focus(true)
                                                                                .w(px(164.0))
                                                                                .h(px(22.0))
                                                                                .px(px(5.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(move || {
                                                                                    theme().card
                                                                                })
                                                                                .text_size(px(12.5))
                                                                                .text_color(move || {
                                                                                    theme()
                                                                                        .foreground
                                                                                }),
                                                                        )
                                                                        .child(
                                                                            button()
                                                                                .accessibility_label(
                                                                                    "Confirm tab rename",
                                                                                )
                                                                                .cursor(
                                                                                    Cursor::Pointer,
                                                                                )
                                                                                .on_press(move || {
                                                                                    commit_tab_rename(
                                                                                        tab_id,
                                                                                    );
                                                                                })
                                                                                .w(px(20.0))
                                                                                .h(px(20.0))
                                                                                .rounded(px(4.0))
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .hover(|s| {
                                                                                    s.bg(move || {
                                                                                        theme()
                                                                                            .accent
                                                                                    })
                                                                                })
                                                                                .child(
                                                                                    icon_view_tinted(
                                                                                        Icon::Check,
                                                                                        12.0,
                                                                                        move || {
                                                                                            theme()
                                                                                                .primary
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            button()
                                                                                .accessibility_label(
                                                                                    "Cancel tab rename",
                                                                                )
                                                                                .cursor(
                                                                                    Cursor::Pointer,
                                                                                )
                                                                                .on_press(move || {
                                                                                    tab_rename_target
                                                                                        .set(None);
                                                                                })
                                                                                .w(px(20.0))
                                                                                .h(px(20.0))
                                                                                .rounded(px(4.0))
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .hover(|s| {
                                                                                    s.bg(move || {
                                                                                        theme()
                                                                                            .accent
                                                                                    })
                                                                                })
                                                                                .child(
                                                                                    icon_view_tinted(
                                                                                        Icon::Close,
                                                                                        11.0,
                                                                                        move || {
                                                                                            theme()
                                                                                                .muted_foreground
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                        )
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || !is_renaming_tab(),
                                                                move || {
                                                                    button()
                                                                        .accessibility_label(
                                                                            move || {
                                                                                Some(SharedString::from(
                                                                                    tab_sig.with(|t| {
                                                                                        format!(
                                                                                            "Switch to tab {}",
                                                                                            t.title
                                                                                        )
                                                                                    }),
                                                                                ))
                                                                            },
                                                                        )
                                                                        .selected(is_active)
                                                                        .cursor(Cursor::Pointer)
                                                                        .on_press(move || {
                                                                            home_open.set(false);
                                                                            hex_mode.set(false);
                                                                            activate_tab_in_context(
                                                                                &cx_click, tab_id,
                                                                            );
                                                                        })
                                                                        .h(move || {
                                                                            px(metrics.tab_height.max(
                                                                                f32::from(
                                                                                    tab_icon_size_px
                                                                                        .get(),
                                                                                ) + 8.0,
                                                                            ))
                                                                        })
                                                                        .pl(px(8.0))
                                                                        .pr(px(6.0))
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap(px(6.0))
                                                                        .hover(|s| {
                                                                            s.bg(move || {
                                                                                theme().accent
                                                                            })
                                                                        })
                                                                        .active(|s| s.opacity(0.84))
                                                                        .focus_visible(|s| {
                                                                            s.outline(px(2.0))
                                                                                .outline_color(
                                                                                    move || {
                                                                                        theme().ring
                                                                                    },
                                                                                )
                                                                        })
                                                                        .child(when(
                                                                            move || {
                                                                                tab_sig
                                                                                    .get()
                                                                                    .tab_color
                                                                                    .is_some()
                                                                            },
                                                                            move || {
                                                                                view()
                                                                                    .w(px(7.0))
                                                                                    .h(px(7.0))
                                                                                    .rounded(px(3.5))
                                                                                    .flex_shrink(0.0)
                                                                                    .bg(move || {
                                                                                        tab_sig
                                                                                            .get()
                                                                                            .tab_color
                                                                                            .map_or_else(
                                                                                                || {
                                                                                                    theme()
                                                                                                        .primary
                                                                                                },
                                                                                                |c| {
                                                                                                    tab_context_menu::stack_color_hsla(c).into()
                                                                                                },
                                                                                            )
                                                                                    })
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            view()
                                                                                .test_id(
                                                                                    "tab-filetype-icon",
                                                                                )
                                                                                .flex_shrink(0.0)
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(dynamic(
                                                                                    move || {
                                                                                        let kind = tab_file_type_icon(
                                                                                            &tab_sig.get(),
                                                                                        );
                                                                                        file_type_icon_view(
                                                                                            kind,
                                                                                            move || {
                                                                                                f32::from(
                                                                                                    tab_icon_size_px
                                                                                                        .get(),
                                                                                                )
                                                                                            },
                                                                                        )
                                                                                        .into_element()
                                                                                    },
                                                                                )),
                                                                        )
                                                                        .child(when(
                                                                            move || {
                                                                                tab_sig.get().pinned
                                                                            },
                                                                            move || {
                                                                                icon_view(
                                                                                    Icon::Pin,
                                                                                    14.5,
                                                                                )
                                                                            },
                                                                        ))
                                                                        .child(when(
                                                                            move || {
                                                                                tab_sig.get().dirty
                                                                            },
                                                                            move || {
                                                                                view()
                                                                                    .test_id(
                                                                                        "tab-dirty-dot",
                                                                                    )
                                                                                    .w(px(6.0))
                                                                                    .h(px(6.0))
                                                                                    .rounded_full()
                                                                                    .flex_shrink(0.0)
                                                                                    .bg(move || {
                                                                                        theme()
                                                                                            .primary
                                                                                    })
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            text(move || {
                                                                                tab_sig.get().title
                                                                            })
                                                                            .text_size(px(13.0))
                                                                            .max_w(px(220.0))
                                                                            .min_w(px(0.0))
                                                                            .truncate()
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .style_when(
                                                                                is_active,
                                                                                |s| {
                                                                                    s.font_weight(
                                                                                        FontWeight::SEMIBOLD,
                                                                                    )
                                                                                },
                                                                            )
                                                                            .text_color(move || {
                                                                                if is_active() {
                                                                                    theme()
                                                                                        .foreground
                                                                                } else {
                                                                                    theme()
                                                                                        .muted_foreground
                                                                                }
                                                                            }),
                                                                        )
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || {
                                                                    !is_renaming_tab()
                                                                        && !tab_sig.get().pinned
                                                                },
                                                                move || {
                                                                    view().mr(px(4.0)).child(
                                                                        close_x_button(
                                                                            format!(
                                                                                "Close {}",
                                                                                tab_sig
                                                                                    .get_untracked()
                                                                                    .title
                                                                            ),
                                                                            20.0,
                                                                            12.5,
                                                                            4.0,
                                                                            move || {
                                                                                close_preview_tab(
                                                                                    tab_id,
                                                                                );
                                                                                cx_close.wb.update(
                                                                                    |w| {
                                                                                        w.close_tab(
                                                                                            tab_id,
                                                                                        );
                                                                                    },
                                                                                );
                                                                                sync_active_tab_into_signals(
                                                                                    &cx_close,
                                                                                );
                                                                                persist_session_state(
                                                                                    SessionSaveScope::SameWorkspace,
                                                                                );
                                                                            },
                                                                        ),
                                                                    )
                                                                },
                                                            ));

                                                        view()
                                                            .flex_shrink(0.0)
                                                            .on_layout(move |b: &Bounds<Points>| {
                                                                layouts_pill.borrow_mut().insert(
                                                                    tab_id,
                                                                    (b.origin.x.0, b.size.width.0),
                                                                );
                                                            })
                                                            .child(
                                                                tab_context_menu::attach_file_tab_context_menu(
                                                                    wb,
                                                                    tab_id,
                                                                    pill,
                                                                    handle_file_tab_menu_action,
                                                                ),
                                                            )
                                                    },
                                                )),
                                        ),
                                )
                                .child(when(
                                    move || {
                                        compute_tab_strip_overflow(
                                            tab_strip_scroll_x.get(),
                                            tab_strip_viewport_w.get(),
                                            tab_strip_content_w.get(),
                                        )
                                        .1
                                    },
                                    move || {
                                        view().window_drag(false).flex_shrink(0.0).child(
                                            button()
                                                .test_id("titlebar-tab-strip-scroll-right")
                                                .accessibility_label("Scroll Open Tabs Right")
                                                .tooltip(bar_tooltip("Scroll Tabs Right"))
                                                .cursor(Cursor::Pointer)
                                                .on_press(move || scroll_tabs_by_dir(1))
                                                .w(px(20.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .items_center()
                                                .justify_center()
                                                .hover(|s| s.bg(move || theme().accent))
                                                .active(|s| s.opacity(0.82))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .child(icon_view_tinted(
                                                    Icon::ChevronRight,
                                                    13.0,
                                                    move || theme().muted_foreground,
                                                )),
                                        )
                                    },
                                ))
                        })
                        // `+` Quick New Buffer Note button
                        .child(
                            view().window_drag(false).flex_shrink(0.0).child(
                                button()
                                    .accessibility_label("New Buffer Note")
                                    .tooltip(bar_tooltip("New Buffer Note (Ctrl+N)"))
                                    .cursor(Cursor::Pointer)
                                    .on_press(move || dispatch(CommandId::NewBufferNote))
                                    .w(move || {
                                        px((f32::from(typst_icon_size_px.get()) + 8.0)
                                            .clamp(28.0, 36.0))
                                    })
                                    .h(move || {
                                        px((f32::from(typst_icon_size_px.get()) + 8.0)
                                            .clamp(28.0, 36.0))
                                    })
                                    .rounded(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(move || theme().accent))
                                    .active(|s| s.opacity(0.82))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(icon_view_sized(Icon::Plus, move || {
                                        f32::from(typst_icon_size_px.get()).clamp(16.0, 26.0)
                                    })),
                            ),
                        )
                        // Trash Restore pill (when items exist in Trash)
                        .child(when(
                            move || wb.with(|w| !w.closed_trash.is_empty()),
                            move || {
                                view().window_drag(false).flex_shrink(0.0).child(
                                    action_button_with_tooltip(
                                        move || {
                                            format!("Trash ({})", wb.with(|w| w.closed_trash.len()))
                                        },
                                        "Restore Last Closed Tab (Ctrl+Shift+T)",
                                        ButtonVariant::Ghost,
                                        move || dispatch(CommandId::RestoreLastClosed),
                                    ),
                                )
                            },
                        ))
                        // Tile Layout toggle
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button_with_tooltip(
                                move || {
                                    wb.with(|w| {
                                        w.current_workspace()
                                            .map_or("Single", |ws| ws.tile_layout.label())
                                    })
                                },
                                "Cycle Editor Tile Layout (Single / Vertical / Grid)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::CycleTileLayout),
                            ),
                        ))
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button_with_tooltip(
                                "Quick Commands (F2)",
                                "Open Quick Commands Palette (F2 / Ctrl+Shift+P)",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::ToggleQuickCommands),
                            ),
                        ))
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button_with_tooltip(
                                move || if dark_mode.get() { "Light" } else { "Dark" },
                                "Toggle App Light / Dark Appearance",
                                ButtonVariant::Ghost,
                                move || dispatch(CommandId::ToggleAppearance),
                            ),
                        ))
                        .child(view().window_drag(false).flex_shrink(0.0).child(
                            action_button_with_tooltip(
                                "Theme",
                                "Cycle Built-In App Theme Family (Neutral, Dracula, Tokyo Night, Catppuccin, Material)",
                                ButtonVariant::Secondary,
                                move || dispatch(CommandId::CycleThemeFamily),
                            ),
                        ))
                        // Fixed 2 cm (~76 logical px) draggable buffer strictly to the left of the
                        // top-right Tab List dropdown icon, keeping the dropdown seated right beside
                        // the 3 native window caption icons on the right (forming a 4-icon cluster).
                        .child(
                            view()
                                .test_id("titlebar-caption-spacer")
                                .w(px(TITLEBAR_DROPDOWN_LEFT_SPACER_PX))
                                .min_w(px(TITLEBAR_DROPDOWN_LEFT_SPACER_PX))
                                .max_w(px(TITLEBAR_DROPDOWN_LEFT_SPACER_PX))
                                .h_full()
                                .flex_shrink(0.0),
                        )
                        .child(tab_list_trigger_button(tab_list_open, move || {
                            dispatch(CommandId::ToggleTabList);
                        })),
                ),
        )
        // 1b. Two-Level Colored Tab Stack Secondary Sub-Row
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
                    .h(px(metrics.stack_subbar_height))
                    .px(px(12.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .bg(move || theme().background)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(
                        view()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded_full()
                            .flex_shrink(0.0)
                            .bg(move || {
                                wb.with(|w| {
                                    w.active_tab()
                                        .and_then(|t| t.stack_id)
                                        .and_then(|sid| w.stacks.iter().find(|s| s.id == sid))
                                        .map_or_else(
                                            || theme().primary,
                                            |s| tab_context_menu::stack_color_hsla(s.color).into(),
                                        )
                                })
                            }),
                    )
                    .child(pill_badge(move || {
                        wb.with(|w| {
                            let sid = w.active_tab().and_then(|t| t.stack_id);
                            sid.and_then(|id| w.stacks.iter().find(|s| s.id == id))
                                .map_or_else(|| "Stack".to_owned(), |s| format!("Stack: {}", s.name))
                        })
                    }))
                    .child(
                        scroll()
                            .horizontal()
                            .scrollbar(false)
                            .smooth_wheel(move || smooth_scrolling.get())
                            .fading_edge_length(move || nsh_core::FadingEdge::both(px(14.0)))
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .flex_row()
                            .items_center()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .h_full()
                                    .flex_shrink(0.0)
                                    .child(each(
                                        move || {
                                            wb.with(|w| {
                                                let Some(sid) =
                                                    w.active_tab().and_then(|t| t.stack_id)
                                                else {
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
                                            let sub_active = move || {
                                                wb.with(|w| w.active_tab().map(|t| t.id) == Some(tid))
                                            };
                                            let is_renaming_sub = move || {
                                                tab_rename_target.get() == Some(tid)
                                            };
                                            let sub_btn = view()
                                                .flex_row()
                                                .items_center()
                                                .on_aux_click(move |ev: &AuxClickEvent| {
                                                    if ev.button == AuxClickButton::Middle
                                                        && !sub_sig.get_untracked().pinned
                                                    {
                                                        if tab_rename_target.get_untracked()
                                                            == Some(tid)
                                                        {
                                                            tab_rename_target.set(None);
                                                        }
                                                        close_preview_tab(tid);
                                                        cx_c.wb.update(|w| {
                                                            w.close_tab(tid);
                                                        });
                                                        sync_active_tab_into_signals(&cx_c);
                                                        persist_session_state(
                                                            SessionSaveScope::SameWorkspace,
                                                        );
                                                    }
                                                })
                                                .child(when(is_renaming_sub, move || {
                                                    input()
                                                        .label("Rename stacked tab")
                                                        .value(move || tab_rename_input.get())
                                                        .on_change(move |v: &str| {
                                                            tab_rename_input.set(v.to_owned());
                                                        })
                                                        .on_submit(move |_: &str| {
                                                            commit_tab_rename(tid);
                                                        })
                                                        .on_key_down(move |ev: &KeyEvent| {
                                                            if ev.key
                                                                .as_str()
                                                                .eq_ignore_ascii_case("Escape")
                                                            {
                                                                tab_rename_target.set(None);
                                                            }
                                                        })
                                                        .auto_correct(false)
                                                        .auto_focus(true)
                                                        .w(px(150.0))
                                                        .h(px(20.0))
                                                        .px(px(5.0))
                                                        .rounded(px(4.0))
                                                        .border_1()
                                                        .border_color(move || theme().ring)
                                                        .bg(move || theme().card)
                                                        .text_xs()
                                                        .text_color(move || theme().foreground)
                                                }))
                                                .child(when(
                                                    move || !is_renaming_sub(),
                                                    move || {
                                                        button()
                                                            .accessibility_label(move || {
                                                                Some(SharedString::from(
                                                                    sub_sig.with(|t| {
                                                                        format!(
                                                                            "Switch to stacked tab {}",
                                                                            t.title
                                                                        )
                                                                    }),
                                                                ))
                                                            })
                                                            .selected(sub_active)
                                                            .cursor(Cursor::Pointer)
                                                            .on_press(move || {
                                                                home_open.set(false);
                                                                activate_tab_in_context(&cx_c, tid);
                                                            })
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded(px(5.0))
                                                            .bg(move || {
                                                                if sub_active() {
                                                                    theme().accent
                                                                } else {
                                                                    theme().sidebar
                                                                }
                                                            })
                                                            .hover(|s| s.bg(move || theme().accent))
                                                            .active(|s| s.opacity(0.84))
                                                            .focus_visible(|s| {
                                                                s.outline(px(2.0)).outline_color(
                                                                    move || theme().ring,
                                                                )
                                                            })
                                                            .child(
                                                                text(move || sub_sig.get().title)
                                                                    .text_xs()
                                                                    .max_w(px(200.0))
                                                                    .min_w(px(0.0))
                                                                    .truncate()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .style_when(sub_active, |s| {
                                                                        s.font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                    })
                                                                    .text_color(move || {
                                                                        if sub_active() {
                                                                            theme().foreground
                                                                        } else {
                                                                            theme().muted_foreground
                                                                        }
                                                                    }),
                                                            )
                                                    },
                                                ));
                                            view().flex_shrink(0.0).child(
                                                tab_context_menu::attach_file_tab_context_menu(
                                                    wb,
                                                    tid,
                                                    sub_btn,
                                                    handle_file_tab_menu_action,
                                                ),
                                            )
                                        },
                                    )),
                            ),
                    )
                    .child(
                        text("Two-Level Stack")
                            .text_xs()
                            .flex_shrink(0.0)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        // 2. Main Workbench Row: Thin 38px 10-Icon Rail + Collapsible Drawer + Editor / Start Page
        .child(
            view()
                .flex_1()
                .flex_row()
                // Left Activity Rail (10 grouped panels + live badges; icon size scales with user setting)
                .child(
                    view()
                        .w(move || {
                            px((f32::from(typst_icon_size_px.get()) + 20.0).clamp(44.0, 58.0))
                        })
                        .py(px(6.0))
                        .gap(px(2.0))
                        .items_center()
                        .bg(move || theme().sidebar)
                        .border_r_1()
                        .border_color(move || theme().border)
                        .child({
                            let rail_style = RailIconStyleSignals {
                                pack: rail_icon_pack,
                                sync_theme: sync_icons_with_theme,
                                family_idx,
                                size_px: typst_icon_size_px,
                            };
                            view()
                                .w_full()
                                .flex_col()
                                .gap(px(2.0))
                                .items_center()
                                // Core Workspace views
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::Explorer,
                                    RailIcon::Explorer,
                                    rail_style,
                                ))
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::Workspaces,
                                    RailIcon::Workspaces,
                                    rail_style,
                                ))
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::BufferNotes,
                                    RailIcon::BufferNotes,
                                    rail_style,
                                ))
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::Search,
                                    RailIcon::Search,
                                    rail_style,
                                ))
                                .child(rail_button_with_badge(
                                    active_panel,
                                    SidePanel::SourceControl,
                                    RailIcon::SourceControl,
                                    rail_style,
                                    move || git_file_badges.with(HashMap::len),
                                    RailBadgeTone::Primary,
                                ))
                                // Group separator between Core Workspace and Studio & Developer Tools
                                .child(rail_divider())
                                // Studio & Developer Tools
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::TypstStudio,
                                    RailIcon::TypstStudio,
                                    rail_style,
                                ))
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::Outline,
                                    RailIcon::Outline,
                                    rail_style,
                                ))
                                .child(rail_button_with_badge(
                                    active_panel,
                                    SidePanel::Diagnostics,
                                    RailIcon::Diagnostics,
                                    rail_style,
                                    move || typst_live.with(|st| st.diagnostic_lines.len()),
                                    RailBadgeTone::Destructive,
                                ))
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::Sessions,
                                    RailIcon::Sessions,
                                    rail_style,
                                ))
                                .child(rail_button(
                                    active_panel,
                                    SidePanel::Terminal,
                                    RailIcon::Terminal,
                                    rail_style,
                                ))
                        })
                        .child(view().flex_1())
                        .child(rail_divider())
                        .child(rail_privacy_shield_button(
                            prevent_screen_capture,
                            RailIconStyleSignals {
                                pack: rail_icon_pack,
                                sync_theme: sync_icons_with_theme,
                                family_idx,
                                size_px: typst_icon_size_px,
                            },
                            move || dispatch(CommandId::ToggleScreenCaptureProtection),
                        ))
                        .child(rail_pack_icon_button(
                            RailIcon::Settings,
                            RailIconStyleSignals {
                                pack: rail_icon_pack,
                                sync_theme: sync_icons_with_theme,
                                family_idx,
                                size_px: typst_icon_size_px,
                            },
                            "Settings (Appearance, Toolbar Icon Size, Typst & Tinymist)",
                            move || settings_open.get(),
                            move || dispatch(CommandId::ToggleSettingsModal),
                        )),
                )
                // Active Side Panel Drawer + Draggable Left/Right Splitter
                .child(when(
                    move || active_panel.get().is_some(),
                    {
                        let cx_drawer = panel_cx;
                        move || {
                            view()
                                .flex_row()
                                .flex_shrink(0.0)
                                .child(side_panel_drawer(
                                    cx_drawer,
                                    sidebar_width_px,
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
                                    move |next_px: u16| {
                                        set_typst_symbol_box_size(next_px);
                                        toast_status.set(SharedString::from(format!(
                                            "Symbol boxes: {next_px}px"
                                        )));
                                    },
                                    toggle_typst_symbol_show_names,
                                ))
                                .child(vertical_resize_handle(
                                    "sidebar-resize-handle",
                                    "Drag left or right to resize side panel",
                                    move || sidebar_drag_start.set(sidebar_width_px.get_untracked()),
                                    move |dx| {
                                        let next = (sidebar_drag_start.get_untracked() + dx)
                                            .clamp(180.0, 560.0);
                                        sidebar_width_px.set(next);
                                    },
                                ))
                        }
                    },
                ))
                // Right Main Column: Start Page OR (Breadcrumbs + Tiled Canvas + Terminal Drawer)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex_col()
                        .bg(move || theme().background)
                        .child(when(
                            move || home_open.get(),
                            {
                                let cx_home = panel_cx;
                                move || {
                                    start_page_view(
                                        wb,
                                        app_icon_style,
                                        start_page_icon_size_px,
                                        start_page_font_size_px,
                                        move |ws_id: WorkspaceId| {
                                            cx_home.wb.update(|w| w.switch_workspace(ws_id));
                                            sync_active_tab_into_signals(&cx_home);
                                        },
                                        move |ws_id: WorkspaceId, tid: TabId| {
                                            home_open.set(false);
                                            hex_mode.set(false);
                                            cx_home.wb.update(|w| {
                                                if w.active_workspace != ws_id {
                                                    w.switch_workspace(ws_id);
                                                }
                                            });
                                            activate_tab_in_context(&cx_home, tid);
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
                                let svc_leader = services_for_leader;
                                view()
                                    .flex_1()
                                    .flex_col()
                                    // Unified Row (3): Breadcrumbs + Preview Tabs (2) + Far-Right Preview Controls (8) & (9)
                                    .child({
                                        let active_breadcrumb_symbol = computed(move || {
                                            let outline = extract_outline(
                                                &analysis_text.get(),
                                                active_lang.get().as_str(),
                                            );
                                            let cursor_line_0 =
                                                current_cursor_line.get().saturating_sub(1)
                                                    as usize;
                                            let crumbs =
                                                compute_breadcrumbs(&outline, cursor_line_0);
                                            crumbs
                                                .last()
                                                .map(|c| c.label.clone())
                                                .unwrap_or_default()
                                        });
                                        view()
                                            .test_id("unified-breadcrumbs-row")
                                            .h(move || {
                                                px((f32::from(typst_icon_size_px.get()) + 16.0)
                                                    .clamp(36.0, 50.0))
                                            })
                                            .px(px(10.0))
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .overflow_hidden()
                                            .bg(move || theme().background)
                                            .border_b_1()
                                            .border_color(move || theme().border)
                                            .child(
                                                view()
                                                    .flex_1()
                                                    .min_w(px(64.0))
                                                    .overflow_hidden()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .child(
                                                        text(move || {
                                                            wb.with(|w| {
                                                                w.current_workspace().map_or_else(
                                                                    || "Workspace".to_owned(),
                                                                    |x| x.name.clone(),
                                                                )
                                                            })
                                                        })
                                                        .text_xs()
                                                        .min_w(px(0.0))
                                                        .number_of_lines(1u32)
                                                        .truncate()
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
                                                    )
                                                    .child(icon_view_tinted(
                                                        Icon::ChevronRight,
                                                        11.0,
                                                        move || theme().muted_foreground,
                                                    ))
                                                    .child(
                                                        text(move || {
                                                            wb.with(|w| {
                                                                w.active_tab().map_or_else(
                                                                    || "Untitled".to_owned(),
                                                                    |t| t.title.clone(),
                                                                )
                                                            })
                                                        })
                                                        .text_xs()
                                                        .min_w(px(0.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .number_of_lines(1u32)
                                                        .truncate()
                                                        .text_color(move || theme().foreground),
                                                    )
                                                    .child(when(
                                                        move || {
                                                            active_breadcrumb_symbol
                                                                .with(|s| !s.is_empty())
                                                        },
                                                        move || {
                                                            view()
                                                                .min_w(px(0.0))
                                                                .flex_shrink(1.0)
                                                                .overflow_hidden()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(5.0))
                                                                .child(icon_view_tinted(
                                                                    Icon::ChevronRight,
                                                                    11.0,
                                                                    move || {
                                                                        theme().muted_foreground
                                                                    },
                                                                ))
                                                                .child(
                                                                    text(move || {
                                                                        active_breadcrumb_symbol
                                                                            .get()
                                                                    })
                                                                    .text_xs()
                                                                    .min_w(px(0.0))
                                                                    .number_of_lines(1u32)
                                                                    .truncate()
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                                )
                                                        },
                                                    )),
                                            )
                                            .child(when(
                                                move || hex_mode.get(),
                                                move || pill_badge("HEX INSPECTOR"),
                                            ))
                                            .child(when(
                                                move || {
                                                    input_profile.get() != InputProfile::Standard
                                                },
                                                move || {
                                                    let leader_count = svc_leader.with(|s| {
                                                        s.which_key
                                                            .lookup(&[])
                                                            .map_or(0, |v| v.len())
                                                    });
                                                    pill_badge(format!(
                                                        "Modal | <Space> ({leader_count} groups)"
                                                    ))
                                                },
                                            ))
                                            // Preview Tabs (2) placed inside the right half of Row (3)
                                            .child(when(
                                                move || {
                                                    !hex_mode.get()
                                                        && preview_area
                                                            .with(PreviewAreaState::is_open)
                                                },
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
                                            ))
                                    })
                                    // Tiled Editor + Draggable Splitter + Native NSH Markdown Preview + Typst Live Preview
                                    .child({
                                        let editor_pane_visible = move || {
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
                                        };
                                        let preview_pane_visible = move || {
                                            !hex_mode.get()
                                                && preview_area.with(|p| {
                                                    let Some(active) = p.active_tab() else {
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
                                        };
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_row()
                                            .on_layout(move |b: &Bounds<Points>| {
                                                let bw = b.size.width.0;
                                                if bw > 100.0
                                                    && (bw - split_row_width.get_untracked()).abs()
                                                        > 1.0
                                                {
                                                    split_row_width.set(bw);
                                                }
                                            })
                                            // Primary Buffer Editor (hidden when active preview is PreviewOnly)
                                            .child(when(
                                                editor_pane_visible,
                                                move || {
                                                    view()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex_col()
                                                        .on_wheel(move |e: &WheelEvent| {
                                                            // Handle ONLY `Ctrl/Cmd + Mouse Wheel` here for independent
                                                            // editor-only 120 Hz GPU compositor zoom. Normal wheel and
                                                            // touchpad scrolling is handled 100% natively by NSH's
                                                            // velocity-preserving smooth wheel glide with zero latency.
                                                            if e.modifiers.ctrl || e.modifiers.cmd {
                                                                let notches =
                                                                    wheel_delta_to_zoom_notches(
                                                                        e.delta,
                                                                    );
                                                                if notches.abs() > 0.001 {
                                                                    let cur_pt =
                                                                        editor_target_font_pt
                                                                            .get_untracked();
                                                                    let scaled = cur_pt
                                                                        * 1.10_f32.powf(notches);
                                                                    let mut next_pt =
                                                                        (scaled * 2.0).round()
                                                                            * 0.5;
                                                                    if (next_pt - cur_pt).abs()
                                                                        < 0.49
                                                                        && notches.abs() >= 0.4
                                                                    {
                                                                        next_pt = cur_pt
                                                                            + notches.signum()
                                                                                * 0.5;
                                                                    }
                                                                    let target_pt =
                                                                        apply_editor_zoom_to(
                                                                            next_pt,
                                                                        );
                                                                    toast_status.set(
                                                                        SharedString::from(format!(
                                                                            "Editor text zoom: {:.1}pt",
                                                                            target_pt
                                                                        )),
                                                                    );
                                                                }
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
                                                                    .relative()
                                                                    .flex_1()
                                                                    .flex_col()
                                                                    // 1. Inline Expandable Git Diff Hunk peek strip (`Alt+F3`)
                                                                    .child(when(
                                                                        move || inline_diff_peek.with(|d| d.open),
                                                                        move || {
                                                                            inline_diff_peek_view(
                                                                                inline_diff_peek,
                                                                                move |act: InlineDiffAction| match act {
                                                                                    InlineDiffAction::PrevHunk => {
                                                                                        inline_diff_peek.update(|d| {
                                                                                            if !d.hunks.is_empty() {
                                                                                                d.active_hunk_idx = if d.active_hunk_idx == 0 {
                                                                                                    d.hunks.len() - 1
                                                                                                } else {
                                                                                                    d.active_hunk_idx - 1
                                                                                                };
                                                                                            }
                                                                                        });
                                                                                        if let Some((_, h)) = inline_diff_peek.with_untracked(|d| {
                                                                                            d.active_hunk().map(|(i, h)| (i, h.clone()))
                                                                                        }) {
                                                                                            jump_to_line_col(h.new_start_1based.max(1), 0);
                                                                                        }
                                                                                    }
                                                                                    InlineDiffAction::NextHunk => {
                                                                                        inline_diff_peek.update(|d| {
                                                                                            if !d.hunks.is_empty() {
                                                                                                d.active_hunk_idx = (d.active_hunk_idx + 1) % d.hunks.len();
                                                                                            }
                                                                                        });
                                                                                        if let Some((_, h)) = inline_diff_peek.with_untracked(|d| {
                                                                                            d.active_hunk().map(|(i, h)| (i, h.clone()))
                                                                                        }) {
                                                                                            jump_to_line_col(h.new_start_1based.max(1), 0);
                                                                                        }
                                                                                    }
                                                                                    InlineDiffAction::RevertHunk(idx) => {
                                                                                        let hunk_opt = inline_diff_peek.with_untracked(|d| d.hunks.get(idx).cloned());
                                                                                        if let Some(hunk) = hunk_opt {
                                                                                            let cur = buffer_text.get_untracked();
                                                                                            let reverted = revert_hunk_in_text(&cur, &hunk);
                                                                                            apply_buffer_edit(reverted, "Reverted Git diff hunk");
                                                                                            open_or_refresh_inline_diff(false);
                                                                                        }
                                                                                    }
                                                                                    InlineDiffAction::StageHunk(idx) => {
                                                                                        let hunk_opt = inline_diff_peek.with_untracked(|d| d.hunks.get(idx).cloned());
                                                                                        let (path_opt, _, _) = resolve_active_file_info();
                                                                                        if let (Some(hunk), Some(path)) = (hunk_opt, path_opt) {
                                                                                            let ws_root = services.with(|s| s.workspace_root.clone());
                                                                                            let rel = path
                                                                                                .strip_prefix(&ws_root)
                                                                                                .unwrap_or(&path)
                                                                                                .to_string_lossy()
                                                                                                .replace('\\', "/");
                                                                                            let patch = build_unified_patch_for_hunk(&rel, &hunk);
                                                                                            spawn(async move {
                                                                                                let ok = blocking(move || {
                                                                                                    use std::io::Write as _;
                                                                                                    let mut child = std::process::Command::new("git")
                                                                                                        .args(["apply", "--cached", "--unidiff-zero", "-"])
                                                                                                        .current_dir(&ws_root)
                                                                                                        .stdin(std::process::Stdio::piped())
                                                                                                        .stdout(std::process::Stdio::null())
                                                                                                        .stderr(std::process::Stdio::piped())
                                                                                                        .spawn()
                                                                                                        .ok()?;
                                                                                                    if let Some(mut stdin) = child.stdin.take() {
                                                                                                        let _ = stdin.write_all(patch.as_bytes());
                                                                                                    }
                                                                                                    let out = child.wait_with_output().ok()?;
                                                                                                    Some(out.status.success())
                                                                                                })
                                                                                                .await
                                                                                                .ok()
                                                                                                .flatten()
                                                                                                .unwrap_or(false);
                                                                                                if ok {
                                                                                                    refresh_git_workspace_and_buffer();
                                                                                                    toast_status.set(SharedString::from("Staged hunk to Git index"));
                                                                                                } else {
                                                                                                    toast_status.set(SharedString::from("Git stage hunk failed (check git status)"));
                                                                                                }
                                                                                            });
                                                                                        }
                                                                                    }
                                                                                    InlineDiffAction::CopyOriginal(idx) => {
                                                                                        let orig = inline_diff_peek.with_untracked(|d| {
                                                                                            d.hunks.get(idx).map(|h| h.old_lines.join("\n"))
                                                                                        });
                                                                                        if let Some(text) = orig {
                                                                                            drop(set_clipboard_text(text));
                                                                                            toast_status.set(SharedString::from("Copied original hunk lines to clipboard"));
                                                                                        }
                                                                                    }
                                                                                    InlineDiffAction::OpenSplitDiff => {
                                                                                        inline_diff_peek.update(|d| d.open = false);
                                                                                        open_split_diff_for(SplitDiffSource::GitHead, None);
                                                                                    }
                                                                                    InlineDiffAction::Close => {
                                                                                        inline_diff_peek.update(|d| d.open = false);
                                                                                    }
                                                                                },
                                                                            )
                                                                        },
                                                                    ))
                                                                    // 3. Editor surface + GPU Minimap side-by-side row
                                                                    .child(
                                                                        view()
                                                                            .relative()
                                                                            .flex_1()
                                                                            .min_h(px(0.0))
                                                                            .flex_row()
                                                                            .child(
                                                                                view()
                                                                                    .relative()
                                                                                    .flex_1()
                                                                                    .min_w(px(0.0))
                                                                                    .flex_col()
                                                                    // Crisp native editor viewport clip (sticky scroll and find bar
                                                                    // remain siblings above it without any blurry GPU scale transform).
                                                                    .child(
                                                                        view()
                                                                            .relative()
                                                                            .flex_1()
                                                                            .min_h(px(0.0))
                                                                            .flex_col()
                                                                            .overflow_hidden()
                                                                            .bg(move || theme().background)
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
                                                                            let buffer_line_digits = computed(move || {
                                                                                let lines = buffer_text.with(|s| {
                                                                                    s.bytes().filter(|&b| b == b'\n').count() + 1
                                                                                });
                                                                                (lines.max(1).ilog10() as usize + 1).max(2)
                                                                            });
                                                                            let active_line_digits = computed(move || {
                                                                                current_cursor_line.get().max(1).ilog10() as usize + 1
                                                                            });
                                                                            let svc_comp = services;
                                                                            let svc_def = services;
                                                                            let ed_for_comp =
                                                                                editor_ref;
                                                                            let ed_for_sync =
                                                                                editor_ref;
                                                                            let ed_for_sel =
                                                                                editor_ref;
                                                                            let ed_for_def =
                                                                                editor_ref;
                                                                            let mounted_tid =
                                                                                tid_sig
                                                                                    .get_untracked();
                                                                            if let Some(saved) =
                                                                                tab_view_states
                                                                                    .with(|map| {
                                                                                        map.get(&mounted_tid)
                                                                                            .cloned()
                                                                                    })
                                                                                && (!saved
                                                                                    .folds
                                                                                    .is_empty()
                                                                                    || saved.top_line
                                                                                        > 0)
                                                                            {
                                                                                let ed_for_restore =
                                                                                    editor_ref;
                                                                                nsh_core::element::after_render(
                                                                                    move || {
                                                                                        if active_tab_id
                                                                                            .get_untracked()
                                                                                            == Some(
                                                                                                mounted_tid,
                                                                                            )
                                                                                            && let Some(
                                                                                                api,
                                                                                            ) = ed_for_restore
                                                                                                .api::<EditorApi>()
                                                                                        {
                                                                                            if !saved
                                                                                                .folds
                                                                                                .is_empty()
                                                                                            {
                                                                                                api.set_folds(
                                                                                                    saved.folds,
                                                                                                );
                                                                                            }
                                                                                            if saved.top_line
                                                                                                > 0
                                                                                                && !smooth_scroll
                                                                                                    .with_untracked(
                                                                                                        |s| s.animating,
                                                                                                    )
                                                                                            {
                                                                                                api.reveal_line_at_top(
                                                                                                    saved.top_line,
                                                                                                );
                                                                                            }
                                                                                        }
                                                                                    },
                                                                                );
                                                                            }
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
                                                                                .font_family(move || {
                                                                                    editor_font_family.with(|fam| {
                                                                                        Some(SharedString::from(
                                                                                            code_font_stack_for(fam),
                                                                                        ))
                                                                                    })
                                                                                })
                                                                                .font_size(move || {
                                                                                    let ui_font_scale =
                                                                                        nsh_core::prelude::font_scale()
                                                                                            .max(0.25);
                                                                                    px(editor_font_size
                                                                                        .get()
                                                                                        / ui_font_scale)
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
                                                                                .scroll_beyond_last_line(move || {
                                                                                    settings::resolve_editor_scroll_beyond(
                                                                                        scroll_beyond_last_line.get(),
                                                                                        scroll_beyond_last_line_count.get(),
                                                                                    )
                                                                                })
                                                                                .indent_guides(true)
                                                                                .active_line(move || {
                                                                                    current_line_style
                                                                                        .get()
                                                                                        .is_enabled()
                                                                                })
                                                                                .styles(move || {
                                                                                    let _fam =
                                                                                        family_idx
                                                                                            .get();
                                                                                    let digits =
                                                                                        buffer_line_digits
                                                                                            .get();
                                                                                    let active_digits =
                                                                                        active_line_digits
                                                                                            .get();
                                                                                    let font_pt =
                                                                                        editor_font_size
                                                                                            .get();
                                                                                    let metrics = compute_gutter_line_number_metrics_for_digits(
                                                                                        digits,
                                                                                        active_digits,
                                                                                        font_pt,
                                                                                    );
                                                                                    build_current_line_editor_styles_for_metrics(
                                                                                        current_line_style
                                                                                            .get(),
                                                                                        dark_mode
                                                                                            .get(),
                                                                                        metrics,
                                                                                    )
                                                                                })
                                                                                .search(move || {
                                                                                    find_bar.with(
                                                                                        EditorFindBarState::to_editor_search,
                                                                                    )
                                                                                })
                                                                                .on_search_change(
                                                                                    move |res: &EditorSearchResult| {
                                                                                        find_bar.update(|fb| {
                                                                                            fb.apply_search_result(res);
                                                                                        });
                                                                                    },
                                                                                )
                                                                                .on_find_with_selection(
                                                                                    move |sel: &String| {
                                                                                        find_bar.update(|fb| {
                                                                                            fb.open_with(false, sel.as_str());
                                                                                        });
                                                                                    },
                                                                                )
                                                                                .completion(move || {
                                                                                    !big_file_status
                                                                                        .with(|b| b.is_big_file)
                                                                                })
                                                                                .completion_trigger_characters(
                                                                                    vec![
                                                                                        SharedString::from("#"),
                                                                                        SharedString::from("."),
                                                                                        SharedString::from("@"),
                                                                                        SharedString::from("<"),
                                                                                        SharedString::from("/"),
                                                                                        SharedString::from(":"),
                                                                                    ],
                                                                                )
                                                                                .decorations(move || {
                                                                                    let big_file = big_file_status.with(|b| b.is_big_file);
                                                                                    let cursor_line0 = current_cursor_line
                                                                                        .get()
                                                                                        .saturating_sub(1);
                                                                                    let cursor_col0 = current_cursor_col.get();
                                                                                    let word_hl_on = auto_highlight_word_enabled.get();
                                                                                    let rainbow_on = rainbow_brackets_enabled.get();
                                                                                    let is_dark_now = dark_mode.get();

                                                                                    let mut decs = static_doc_decs_memo.get();
                                                                                    color_swatch_decs_memo.with(|sw| {
                                                                                        decs.extend(sw.iter().cloned());
                                                                                    });
                                                                                    line_scoped_decs_memo.with(|ls| {
                                                                                        decs.extend(ls.iter().cloned());
                                                                                    });
                                                                                    flash_state.with(|flash| {
                                                                                        if flash.active {
                                                                                            decs.extend(build_flash_jump_decorations(
                                                                                                &flash.matches,
                                                                                            ));
                                                                                        }
                                                                                    });
                                                                                    if !big_file {
                                                                                        if word_hl_on {
                                                                                            let tint_bg = if is_dark_now {
                                                                                                hsla(0.56, 0.72, 0.56, 0.16)
                                                                                            } else {
                                                                                                hsla(0.56, 0.85, 0.45, 0.14)
                                                                                            };
                                                                                            let active_bg = if is_dark_now {
                                                                                                hsla(0.56, 0.82, 0.60, 0.30)
                                                                                            } else {
                                                                                                hsla(0.56, 0.88, 0.45, 0.28)
                                                                                            };
                                                                                            let (word_decs, summary) = selected_text_sig.with(|sel| {
                                                                                                analysis_text.with(|src| {
                                                                                                    compute_auto_word_highlight_decorations(
                                                                                                        src,
                                                                                                        cursor_line0,
                                                                                                        cursor_col0,
                                                                                                        sel,
                                                                                                        200,
                                                                                                        tint_bg,
                                                                                                        active_bg,
                                                                                                    )
                                                                                                })
                                                                                            });
                                                                                            if word_match_summary.get_untracked() != summary {
                                                                                                untracked(|| {
                                                                                                    word_match_summary.set(summary);
                                                                                                });
                                                                                            }
                                                                                            decs.extend(word_decs);
                                                                                        }
                                                                                        if rainbow_on {
                                                                                            let active_pair_bg = if is_dark_now {
                                                                                                hsla(0.14, 0.85, 0.58, 0.24)
                                                                                            } else {
                                                                                                hsla(0.14, 0.90, 0.50, 0.22)
                                                                                            };
                                                                                            rainbow_bracket_cache_memo.with(|cache| {
                                                                                                if !cache.is_empty() {
                                                                                                    decs.extend(cache.decorations_for_cursor(
                                                                                                        cursor_line0,
                                                                                                        cursor_col0,
                                                                                                        active_pair_bg,
                                                                                                    ));
                                                                                                }
                                                                                            });
                                                                                        }
                                                                                    }
                                                                                    decs
                                                                                })
                                                                                .on_text_press(move |ev: &EditorTextPressEvent| {
                                                                                    // 1. Left-Click on a squiggled misspelled word:
                                                                                    //    pop up ranked corrections + Add to Dictionary / Ignore!
                                                                                    if !ev.modifiers.ctrl
                                                                                        && !ev.modifiers.cmd
                                                                                        && !ev.modifiers.shift
                                                                                        && !ev.modifiers.alt
                                                                                        && spell_check_enabled.get_untracked()
                                                                                    {
                                                                                        let hit = live_spell_issues.with_untracked(|list| {
                                                                                            list.iter()
                                                                                                .find(|i| {
                                                                                                    i.line == ev.position.line
                                                                                                        && ev.position.column >= i.start_col
                                                                                                        && ev.position.column <= i.end_col
                                                                                                })
                                                                                                .cloned()
                                                                                        });
                                                                                        if let Some(issue) = hit {
                                                                                            let (clamped_x, clamped_y) = clamp_editor_popover(
                                                                                                ev.page_position.x.0,
                                                                                                ev.page_position.y.0 + 18.0,
                                                                                                304.0,
                                                                                                340.0,
                                                                                            );
                                                                                            spell_quick_fix.set(SpellQuickFixState {
                                                                                                open: true,
                                                                                                x: clamped_x,
                                                                                                y: clamped_y,
                                                                                                issue: Some(issue),
                                                                                            });
                                                                                            return;
                                                                                        }
                                                                                        if spell_quick_fix.with_untracked(|s| s.open) {
                                                                                            spell_quick_fix.update(|s| s.open = false);
                                                                                        }
                                                                                    }
                                                                                    // 2. Inline color swatch square click (or Alt+Click anywhere on a color literal)
                                                                                    //    opens the Full Color Picker. Plain clicks inside the literal
                                                                                    //    text (`rgb("#003|366")`) keep normal caret placement so editing is never interrupted!
                                                                                    if ev.modifiers.ctrl || ev.modifiers.cmd || ev.modifiers.shift || ev.clicks != 1 {
                                                                                        return;
                                                                                    }
                                                                                    let src = buffer_text.get_untracked();
                                                                                    if ev.modifiers.alt {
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
                                                                                    } else if color_swatches_enabled.get_untracked()
                                                                                        && let Some(m) = find_color_match_at_swatch_click(
                                                                                            &src,
                                                                                            ev.position.line,
                                                                                            ev.position.column,
                                                                                        )
                                                                                    {
                                                                                        let _ = open_color_picker_at_byte(
                                                                                            m.byte_start,
                                                                                            ev.page_position.x.0,
                                                                                            ev.page_position.y.0 + 18.0,
                                                                                        );
                                                                                    }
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
                                                                                        if (editor_scroll_x.get_untracked() - offset.x.0).abs() > 0.5 {
                                                                                            editor_scroll_x.set(offset.x.0);
                                                                                        }
                                                                                        if (editor_scroll_max_y.get_untracked() - max_y).abs() > 0.5 {
                                                                                            editor_scroll_max_y.set(max_y);
                                                                                        }
                                                                                        let next_vh = size.height.0.max(120.0);
                                                                                        if (editor_viewport_h.get_untracked() - next_vh).abs() > 0.5 {
                                                                                            editor_viewport_h.set(next_vh);
                                                                                        }
                                                                                        let line_h = (editor_font_size.get_untracked() * 1.54).max(10.0);
                                                                                        let next_top = (offset.y.0.max(0.0) / line_h).floor() as u32;
                                                                                        if editor_top_line.get_untracked() != next_top {
                                                                                            editor_top_line.set(next_top);
                                                                                        }
                                                                                        if let Some(tid) = active_tab_id.get_untracked() {
                                                                                            tab_view_states.with(|map| {
                                                                                                map.entry(tid).or_default().top_line = next_top;
                                                                                            });
                                                                                        }
                                                                                        cursor_rig.reset();
                                                                                        // Let NSH Windows' native GPU-paced smooth wheel glide (`wheel_step`)
                                                                                        // drive wheel/touchpad scrolling with ZERO rewind-and-ease latency and
                                                                                        // ZERO per-frame signal writes. Only cancel an active programmatic
                                                                                        // glide (Go to Line / Outline / SyncTeX) if the user scrolls manually.
                                                                                        if smooth_scroll.with_untracked(|s| {
                                                                                            s.animating || s.suppress_next_scroll_events > 0
                                                                                        }) {
                                                                                            smooth_scroll.update(|st| {
                                                                                                let _ = st.on_observed_scroll(
                                                                                                    offset.y.0,
                                                                                                    max_y,
                                                                                                );
                                                                                            });
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_fold_change(
                                                                                    move |folds: &Vec<EditorFoldRange>| {
                                                                                        if let Some(tid) = active_tab_id.get_untracked() {
                                                                                            tab_view_states.with(|map| {
                                                                                                map.entry(tid).or_default().folds = folds.clone();
                                                                                            });
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_paste(move |ev: &PasteEvent| {
                                                                                    if ev.files.is_empty() {
                                                                                        return;
                                                                                    }
                                                                                    let lang_now = active_lang.get_untracked();
                                                                                    let active_title = wb.with_untracked(|w| {
                                                                                        w.active_tab().map_or_else(String::new, |t| t.title.clone())
                                                                                    });
                                                                                    let is_typst = is_typst_document(lang_now.as_str(), &active_title);
                                                                                    let is_md = !is_typst && is_markdown_language(lang_now.as_str());
                                                                                    if !is_typst && !is_md {
                                                                                        return;
                                                                                    }
                                                                                    let Some((bytes, ext)) = ev.files.iter().find_map(|f| {
                                                                                        if f.data.is_empty() {
                                                                                            return None;
                                                                                        }
                                                                                        pasted_image_extension(&f.mime, &f.name)
                                                                                            .map(|ext| (f.data.clone(), ext))
                                                                                    }) else {
                                                                                        return;
                                                                                    };
                                                                                    let on_paste_dir = services
                                                                                        .with(|s| s.user_settings.typst_on_paste_dir.clone());
                                                                                    let workspace_root =
                                                                                        services.with(|s| s.workspace_root.clone());
                                                                                    let doc_path = wb.with_untracked(|w| {
                                                                                        w.active_tab().and_then(|t| match &t.kind {
                                                                                            TabKind::File { path: Some(p) } => {
                                                                                                Some(PathBuf::from(p))
                                                                                            }
                                                                                            _ => None,
                                                                                        })
                                                                                    });
                                                                                    let doc_dir = doc_path
                                                                                        .as_deref()
                                                                                        .and_then(std::path::Path::parent)
                                                                                        .map_or_else(|| workspace_root.clone(), PathBuf::from);
                                                                                    match save_clipboard_image_to_assets(
                                                                                        &workspace_root,
                                                                                        doc_path.as_deref().and_then(std::path::Path::parent),
                                                                                        &on_paste_dir,
                                                                                        &bytes,
                                                                                        ext,
                                                                                    ) {
                                                                                        Ok((saved_path, rel)) => {
                                                                                            let snippet = if is_md {
                                                                                                let rel_posix = rel.replace('\\', "/");
                                                                                                format!("![image]({rel_posix})")
                                                                                            } else {
                                                                                                format_typst_dropped_asset(
                                                                                                    &saved_path,
                                                                                                    &doc_dir,
                                                                                                    false,
                                                                                                )
                                                                                            };
                                                                                            insert_snippet_at_caret(
                                                                                                snippet,
                                                                                                "Pasted image from clipboard",
                                                                                            );
                                                                                        }
                                                                                        Err(err) => {
                                                                                            toast_status.set(SharedString::from(format!(
                                                                                                "Clipboard image save failed: {err}"
                                                                                            )));
                                                                                        }
                                                                                    }
                                                                                })
                                                                                .on_hover(move |ev: &EditorHoverEvent| {
                                                                                    trigger_typst_hover_at(
                                                                                        ev.position.line,
                                                                                        ev.position.column,
                                                                                        ev.page_bounds.origin.x.0,
                                                                                        ev.page_bounds.origin.y.0,
                                                                                        ev.page_bounds.size.height.0.max(18.0),
                                                                                        false,
                                                                                    );
                                                                                })
                                                                                .on_hover_end(move || {
                                                                                    schedule_hover_dismiss(hover_card, 280);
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
                                                                                        cursor_rig.sync_from_editor(
                                                                                            ed_for_sel,
                                                                                            cursor_motion_style.get_untracked(),
                                                                                            cursor_motion_speed_pct.get_untracked(),
                                                                                            resolve_motion_mode(),
                                                                                        );
                                                                                        if let Some(api) = ed_for_sel.api::<EditorApi>() {
                                                                                            let sel_txt = api.selected_text();
                                                                                            if selected_text_sig.with_untracked(|cur| cur != &sel_txt) {
                                                                                                selected_text_sig.set(sel_txt);
                                                                                            }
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
                                                                                         let mut moved_line = false;
                                                                                        if let Some(last) = sels.last() {
                                                                                            let line_1 = last.head.line.saturating_add(1);
                                                                                            let col_0 = last.head.column;
                                                                                            let line_changed = current_cursor_line.get_untracked() != line_1;
                                                                                            let col_changed = current_cursor_col.get_untracked() != col_0;
                                                                                            moved_line = line_changed;
                                                                                            if line_changed {
                                                                                                current_cursor_line.set(line_1);
                                                                                            }
                                                                                            if col_changed {
                                                                                                current_cursor_col.set(col_0);
                                                                                            }
                                                                                            if (line_changed || col_changed)
                                                                                                && remember_last_session.get_untracked()
                                                                                                && session_file_sig.with_untracked(Option::is_some)
                                                                                            {
                                                                                                let next_seq = session_cursor_save_seq
                                                                                                    .get_untracked()
                                                                                                    .wrapping_add(1);
                                                                                                session_cursor_save_seq.set(next_seq);
                                                                                                spawn(async move {
                                                                                                    timer(Duration::from_millis(450)).await;
                                                                                                    if session_cursor_save_seq.get_untracked() == next_seq {
                                                                                                        persist_session_state(SessionSaveScope::SameWorkspace);
                                                                                                    }
                                                                                                });
                                                                                            }
                                                                                        }
                                                                                        if suppress_editor_sync.get_untracked() {
                                                                                            suppress_editor_sync.set(false);
                                                                                            return;
                                                                                        }
                                                                                        // Only sync preview scroll when the cursor changes lines AND the target
                                                                                        // position is outside the currently visible viewport band, preventing
                                                                                        // the preview from bouncing on every character typed!
                                                                                        if moved_line
                                                                                            && let Some(first) = sels.first()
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
                                                                                                let cur_y = preview_scroll_y.get_untracked();
                                                                                                let (_, vh) = preview_viewport_size.get_untracked();
                                                                                                let target_raw_y = y + 80.0;
                                                                                                let outside_view = target_raw_y < cur_y + 24.0
                                                                                                    || target_raw_y > cur_y + vh.max(240.0) - 96.0;
                                                                                                let user_scrolling_preview = preview_last_user_scroll_at
                                                                                                    .get_untracked()
                                                                                                    .is_some_and(|t| {
                                                                                                        t.elapsed() < Duration::from_millis(750)
                                                                                                    });
                                                                                                if !user_scrolling_preview
                                                                                                    && outside_view
                                                                                                    && (y - cur_y).abs() > 36.0
                                                                                                {
                                                                                                    preview_scroll_ref.scroll_to(
                                                                                                        nsh_core::geometry::point(px(0.0), px(y)),
                                                                                                        smooth_scrolling.get_untracked(),
                                                                                                    );
                                                                                                    preview_scroll_y.set(y);
                                                                                                }
                                                                                                if preview_current_page.get_untracked() != target.page_index {
                                                                                                    preview_current_page.set(target.page_index);
                                                                                                }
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
                                                                                    typst_symbols_focused.set(false);
                                                                                    editor_focus_rev.update(|r| {
                                                                                        *r = r.wrapping_add(1);
                                                                                    });
                                                                                })
                                                                                .on_blur(move || {
                                                                                    editor_focused.set(false);
                                                                                    editor_completion_open.set(false);
                                                                                    completion_flow.update(CompletionFlowController::cancel_pending);
                                                                                })
                                                                                .on_completion_accept(
                                                                                    move |ev: &nsh_base::editor::EditorCompletionAcceptEvent| {
                                                                                        editor_completion_open.set(false);
                                                                                        completion_recency.update(|r| {
                                                                                            r.record_acceptance(ev.item.label.as_str());
                                                                                        });
                                                                                    },
                                                                                )
                                                                                .on_completion_request(
                                                                                    move |req: &EditorCompletionRequest| {
                                                                                        if big_file_status.with_untracked(|b| b.is_big_file) {
                                                                                            return;
                                                                                        }
                                                                                        let mut ticket = None;
                                                                                        completion_flow.update(|flow| {
                                                                                            let (t, _) = flow.begin_request(u64::from(req.id));
                                                                                            ticket = Some(t);
                                                                                        });
                                                                                        let Some(ticket) = ticket else {
                                                                                            return;
                                                                                        };
                                                                                        let src = buffer_text.get_untracked();
                                                                                        let lang = active_lang.get_untracked();
                                                                                        let active_tid = active_tab_id.get_untracked().map(|t| t.0);
                                                                                        let line_text = src
                                                                                            .lines()
                                                                                            .nth(req.position.line as usize)
                                                                                            .unwrap_or("");
                                                                                        let ws_root = svc_comp.with(|s| s.workspace_root.clone());
                                                                                        let doc_dir = wb.with_untracked(|w| {
                                                                                            w.active_tab().and_then(|t| match &t.kind {
                                                                                                TabKind::File { path: Some(p) } => {
                                                                                                    std::path::Path::new(p)
                                                                                                        .parent()
                                                                                                        .map(PathBuf::from)
                                                                                                }
                                                                                                _ => None,
                                                                                            })
                                                                                        });
                                                                                        let path_ctx = extract_path_context_at_cursor(
                                                                                            line_text,
                                                                                            req.position.column,
                                                                                        );

                                                                                        let collect_ranked_local = |lang_override: &str, max_n: usize| -> Vec<EditorCompletionItem> {
                                                                                            let fallback_idx = workspace_token_pool.with_untracked(|pool| {
                                                                                                if active_tid.and_then(|id| pool.get_tab(id)).is_some() {
                                                                                                    None
                                                                                                } else {
                                                                                                    Some(BufferTokenIndex::from_source(&src))
                                                                                                }
                                                                                            });
                                                                                            let local_query = LocalCompletionQuery {
                                                                                                query: &req.query,
                                                                                                line_text,
                                                                                                cursor_line: req.position.line,
                                                                                                cursor_col_utf16: req.position.column,
                                                                                                language: lang_override,
                                                                                                active_tab_id: active_tid,
                                                                                                active_doc_dir: doc_dir.as_deref(),
                                                                                                workspace_root: Some(ws_root.as_path()),
                                                                                                max_results: max_n,
                                                                                            };
                                                                                            let cands = workspace_token_pool.with_untracked(|pool| {
                                                                                                let active_ref = active_tid
                                                                                                    .and_then(|id| pool.get_tab(id))
                                                                                                    .or(fallback_idx.as_ref());
                                                                                                let empty_idx = BufferTokenIndex::new();
                                                                                                let idx = active_ref.unwrap_or(&empty_idx);
                                                                                                completion_recency.with_untracked(|recency| {
                                                                                                    collect_local_completions(&local_query, idx, pool, recency)
                                                                                                })
                                                                                            });
                                                                                            cands
                                                                                                .into_iter()
                                                                                                .map(|c| {
                                                                                                    let kind = match c.source {
                                                                                                        CompletionSourceKind::Path => {
                                                                                                            if c.label.ends_with('/') {
                                                                                                                EditorCompletionKind::Folder
                                                                                                            } else {
                                                                                                                EditorCompletionKind::File
                                                                                                            }
                                                                                                        }
                                                                                                        CompletionSourceKind::Snippet => EditorCompletionKind::Snippet,
                                                                                                        CompletionSourceKind::Keyword => EditorCompletionKind::Keyword,
                                                                                                        CompletionSourceKind::Buffer | CompletionSourceKind::OpenTab => {
                                                                                                            EditorCompletionKind::Text
                                                                                                        }
                                                                                                        CompletionSourceKind::Lsp => EditorCompletionKind::Variable,
                                                                                                    };
                                                                                                    row_to_editor_item(RankedCompletionRow {
                                                                                                        label: c.label,
                                                                                                        insert_text: c.insert_text,
                                                                                                        is_snippet: c.is_snippet,
                                                                                                        kind,
                                                                                                        detail: c.detail,
                                                                                                        documentation: c.documentation,
                                                                                                        score: c.score,
                                                                                                    })
                                                                                                })
                                                                                                .collect()
                                                                                        };

                                                                                        // Typst Universe `@preview/...` and `@local/...` package import autocomplete:
                                                                                        // intercepts BEFORE filesystem `path_ctx` so `#import "@preview/xxx"` instantaneously
                                                                                        // suggests all 1,853+ Typst Universe & locally cached packages right at the caret!
                                                                                        if lang.as_str() == "typst" {
                                                                                            let cursor_byte = utf16_pos_to_byte_offset(
                                                                                                &src,
                                                                                                req.position.line,
                                                                                                req.position.column,
                                                                                            );
                                                                                            if let Some(pkg_ctx) =
                                                                                                detect_package_import_context(&src, cursor_byte)
                                                                                            {
                                                                                                if !universe_sync_started.get_untracked() {
                                                                                                    universe_sync_started.set(true);
                                                                                                    let gate = svc_comp.with(|s| s.net_gate.clone());
                                                                                                    spawn(async move {
                                                                                                        let _ = blocking(move || {
                                                                                                            sync_typst_universe_index_online(&gate)
                                                                                                        })
                                                                                                        .await;
                                                                                                    });
                                                                                                }
                                                                                                let replace_range = EditorRange::new(
                                                                                                    byte_offset_to_utf16_pos(
                                                                                                        &src,
                                                                                                        pkg_ctx.replace_start_byte,
                                                                                                    ),
                                                                                                    byte_offset_to_utf16_pos(
                                                                                                        &src,
                                                                                                        pkg_ctx.replace_end_byte,
                                                                                                    ),
                                                                                                );
                                                                                                let candidates = search_typst_packages(&pkg_ctx, 40);
                                                                                                let items: Vec<EditorCompletionItem> = candidates
                                                                                                    .into_iter()
                                                                                                    .enumerate()
                                                                                                    .map(|(idx, c)| {
                                                                                                        let mut item = EditorCompletionItem::new(c.spec.clone());
                                                                                                        item.kind = Some(if c.is_namespace_pick {
                                                                                                            EditorCompletionKind::Folder
                                                                                                        } else if c.is_version_pick {
                                                                                                            EditorCompletionKind::Value
                                                                                                        } else {
                                                                                                            EditorCompletionKind::Module
                                                                                                        });
                                                                                                        let source_tag = if c.cached_locally {
                                                                                                            "Cached"
                                                                                                        } else if c.namespace == "local" {
                                                                                                            "@local"
                                                                                                        } else {
                                                                                                            "Universe"
                                                                                                        };
                                                                                                        item.detail = Some(SharedString::from(if c.is_namespace_pick {
                                                                                                            source_tag.to_owned()
                                                                                                        } else {
                                                                                                            format!("v{} | {source_tag}", c.version)
                                                                                                        }));
                                                                                                        let mut doc_lines = Vec::new();
                                                                                                        if !c.is_namespace_pick && !c.latest_version.is_empty() {
                                                                                                            if let Some(ref called) = pkg_ctx.current_full_version {
                                                                                                                let ver_status = if called == &c.latest_version {
                                                                                                                    "Up to date"
                                                                                                                } else if c.all_versions.iter().any(|v| v == called) {
                                                                                                                    "Newer version available"
                                                                                                                } else {
                                                                                                                    "Version not in index"
                                                                                                                };
                                                                                                                doc_lines.push(format!(
                                                                                                                    "Called: v{called} | Latest: v{} ({ver_status})",
                                                                                                                    c.latest_version
                                                                                                                ));
                                                                                                            } else {
                                                                                                                doc_lines.push(format!("Latest: v{}", c.latest_version));
                                                                                                            }
                                                                                                        }
                                                                                                        if !c.description.is_empty() {
                                                                                                            doc_lines.push(c.description.clone());
                                                                                                        }
                                                                                                        let mut meta = Vec::new();
                                                                                                        if !c.license.is_empty() {
                                                                                                            meta.push(c.license.clone());
                                                                                                        }
                                                                                                        if !c.author.is_empty() {
                                                                                                            meta.push(c.author.clone());
                                                                                                        }
                                                                                                        if let Some(ref updated) = c.updated_date {
                                                                                                            meta.push(format!("Updated: {updated}"));
                                                                                                        }
                                                                                                        if !c.categories.is_empty() {
                                                                                                            meta.push(c.categories.join(", "));
                                                                                                        }
                                                                                                        if !meta.is_empty() {
                                                                                                            doc_lines.push(meta.join(" | "));
                                                                                                        }
                                                                                                        if c.all_versions.len() > 1 {
                                                                                                            let vers: Vec<&str> = c
                                                                                                                .all_versions
                                                                                                                .iter()
                                                                                                                .take(6)
                                                                                                                .map(String::as_str)
                                                                                                                .collect();
                                                                                                            doc_lines.push(format!("Versions: {}", vers.join(", ")));
                                                                                                        }
                                                                                                        if !c.is_namespace_pick {
                                                                                                            doc_lines.push(format!(
                                                                                                                "#import \"{}\": *",
                                                                                                                c.spec
                                                                                                            ));
                                                                                                        }
                                                                                                        if !doc_lines.is_empty() {
                                                                                                            item.documentation =
                                                                                                                Some(SharedString::from(doc_lines.join("\n")));
                                                                                                        }
                                                                                                        item.insert_text = Some(SharedString::from(c.insert_text));
                                                                                                        let mut filter_parts = vec![
                                                                                                            c.spec.clone(),
                                                                                                            c.name.clone(),
                                                                                                            c.version.clone(),
                                                                                                        ];
                                                                                                        if !c.keywords.is_empty() {
                                                                                                            filter_parts.push(c.keywords.join(" "));
                                                                                                        }
                                                                                                        item.filter_text = Some(SharedString::from(filter_parts.join(" ")));
                                                                                                        item.sort_text = Some(SharedString::from(format!("{idx:04}")));
                                                                                                        item.range = Some(replace_range);
                                                                                                        item
                                                                                                    })
                                                                                                    .collect();
                                                                                                editor_completion_open.set(!items.is_empty());
                                                                                                if !items.is_empty()
                                                                                                    && let Some(api) = ed_for_comp.api::<EditorApi>()
                                                                                                {
                                                                                                    api.present_completions(req.id, items, Some(false));
                                                                                                }
                                                                                                return;
                                                                                            }
                                                                                        }

                                                                                        // Non-Typst documents OR quoted filesystem path contexts (`#image("assets/...")`,
                                                                                        // `![](...)`, imports) use our blazing-fast pure-Rust multi-source ensemble ranker!
                                                                                        if lang.as_str() != "typst" || path_ctx.is_some() {
                                                                                            let items = collect_ranked_local(lang.as_str(), 28);
                                                                                            editor_completion_open.set(!items.is_empty());
                                                                                            if !items.is_empty()
                                                                                                && let Some(api) = ed_for_comp.api::<EditorApi>()
                                                                                            {
                                                                                                api.present_completions(req.id, items, Some(false));
                                                                                            }
                                                                                            return;
                                                                                        }

                                                                                        let trigger_ch = req.character.as_deref();
                                                                                        let cursor_byte = utf16_pos_to_byte_offset(
                                                                                            &src,
                                                                                            req.position.line,
                                                                                            req.position.column,
                                                                                        );
                                                                                        let is_cmd_ctx = is_typst_command_position(
                                                                                            &src,
                                                                                            cursor_byte,
                                                                                            trigger_ch,
                                                                                        );
                                                                                        // Plain Typst prose: ensemble-ranked buffer + open-tab words only
                                                                                        // (quiet on < 2 chars, zero Typst command/snippet doc hover noise).
                                                                                        if !is_cmd_ctx {
                                                                                            if req.query.chars().count() < 2 {
                                                                                                editor_completion_open.set(false);
                                                                                                return;
                                                                                            }
                                                                                            let items = collect_ranked_local("text", 20);
                                                                                            editor_completion_open.set(!items.is_empty());
                                                                                            if !items.is_empty()
                                                                                                && let Some(api) = ed_for_comp.api::<EditorApi>()
                                                                                            {
                                                                                                api.present_completions(req.id, items, Some(false));
                                                                                            }
                                                                                            return;
                                                                                        }

                                                                                        let user_snips = svc_comp
                                                                                            .with(|s| s.user_typst_snippets.clone());
                                                                                        let instant_items =
                                                                                            build_typst_editor_completions(
                                                                                                &req.query,
                                                                                                trigger_ch,
                                                                                                &src,
                                                                                                cursor_byte,
                                                                                                &user_snips,
                                                                                            );
                                                                                        let req_id = req.id;
                                                                                        let pos = req.position;
                                                                                        let query_owned = req.query.clone();
                                                                                        let has_lsp = svc_comp.with(|s| s.tinymist_lsp_handle());

                                                                                        // Client-side LSP cache check (`D4`): 0 ms prefix refinement without IPC!
                                                                                        if let Some((_, ref uri)) = has_lsp
                                                                                            && let Some(cached_merged) = lsp_completion_cache.with_untracked(|cache| {
                                                                                                cache
                                                                                                    .lookup_reusable(
                                                                                                        uri,
                                                                                                        pos.line,
                                                                                                        pos.column,
                                                                                                        &query_owned,
                                                                                                        trigger_ch,
                                                                                                        DEFAULT_LSP_CACHE_TTL,
                                                                                                    )
                                                                                                    .map(|cached| {
                                                                                                        merge_ranked_and_lsp_items(
                                                                                                            instant_items.clone(),
                                                                                                            cached,
                                                                                                            &query_owned,
                                                                                                            36,
                                                                                                        )
                                                                                                    })
                                                                                            })
                                                                                        {
                                                                                            editor_completion_open.set(!cached_merged.is_empty());
                                                                                            if let Some(api) = ed_for_comp.api::<EditorApi>() {
                                                                                                api.present_completions(req_id, cached_merged, Some(false));
                                                                                            }
                                                                                            return;
                                                                                        }

                                                                                        editor_completion_open.set(!instant_items.is_empty());
                                                                                        if let Some(api) = ed_for_comp.api::<EditorApi>() {
                                                                                            api.present_completions(
                                                                                                req_id,
                                                                                                instant_items.clone(),
                                                                                                Some(has_lsp.is_some()),
                                                                                            );
                                                                                        }
                                                                                        if let Some((lsp, uri)) = has_lsp {
                                                                                            let stem_start_col = pos.column.saturating_sub(query_owned.encode_utf16().count() as u32);
                                                                                            let uri_for_cache = uri.clone();
                                                                                            spawn(async move {
                                                                                                let lsp_res = blocking(move || {
                                                                                                    lsp.request_completions(
                                                                                                        &uri,
                                                                                                        pos.line,
                                                                                                        pos.column,
                                                                                                        DEFAULT_LSP_BUDGET,
                                                                                                    )
                                                                                                })
                                                                                                .await;
                                                                                                // Generation-stamped flow control (`D4`): drop stale async responses!
                                                                                                if !completion_flow.with_untracked(|f| f.is_current(ticket)) {
                                                                                                    return;
                                                                                                }
                                                                                                if let Ok(extra) = lsp_res
                                                                                                    && !extra.is_empty()
                                                                                                {
                                                                                                    lsp_completion_cache.update(|cache| {
                                                                                                        cache.store(
                                                                                                            uri_for_cache,
                                                                                                            pos.line,
                                                                                                            stem_start_col,
                                                                                                            query_owned.clone(),
                                                                                                            false,
                                                                                                            extra.clone(),
                                                                                                        );
                                                                                                    });
                                                                                                    let merged = merge_ranked_and_lsp_items(
                                                                                                        instant_items,
                                                                                                        &extra,
                                                                                                        &query_owned,
                                                                                                        36,
                                                                                                    );
                                                                                                    editor_completion_open.set(!merged.is_empty());
                                                                                                    if let Some(api) = ed_for_comp.api::<EditorApi>() {
                                                                                                        api.present_completions(req_id, merged, Some(false));
                                                                                                    }
                                                                                                }
                                                                                            });
                                                                                        }
                                                                                    },
                                                                                )
                                                                                .on_change(
                                                                                    move |next: &SharedString| {
                                                                                        if spell_quick_fix.with_untracked(|s| s.open) {
                                                                                            spell_quick_fix.update(|s| s.open = false);
                                                                                        }
                                                                                        let updated = next.to_string();
                                                                                        let prev_text = buffer_text.get_untracked();
                                                                                        if updated != prev_text {
                                                                                            if snippet_session.with_untracked(|s| {
                                                                                                s.as_ref().is_some_and(SnippetSession::is_active)
                                                                                            }) {
                                                                                                snippet_session.update(|opt| {
                                                                                                    if let Some(sess) = opt.as_mut() {
                                                                                                        sync_snippet_session_after_edit(
                                                                                                            sess,
                                                                                                            &prev_text,
                                                                                                            &updated,
                                                                                                        );
                                                                                                    }
                                                                                                });
                                                                                            }
                                                                                            on_editor_text_changed(
                                                                                                updated,
                                                                                                "Edited",
                                                                                            );
                                                                                        }
                                                                                        let ed_anim = ed_for_sel;
                                                                                        let mode = resolve_motion_mode();
                                                                                        let style = cursor_motion_style.get_untracked();
                                                                                        let speed_pct = cursor_motion_speed_pct.get_untracked();
                                                                                        spawn(async move {
                                                                                            next_frame().await;
                                                                                            cursor_rig.sync_from_editor(ed_anim, style, speed_pct, mode);
                                                                                        });
                                                                                    },
                                                                                )
                                                                        },
                                                                    ))
                                                                    .child(cursor_rig.overlay_view(
                                                                        move || {
                                                                            let c = theme().primary;
                                                                            if dark_mode.get() {
                                                                                c.dark
                                                                            } else {
                                                                                c.light
                                                                            }
                                                                        },
                                                                        cursor_motion_style,
                                                                    ))
                                                                    )
                                                                    // Sticky Scroll pinned scope & Markdown/Typst heading overlay
                                                                    // (absolutely positioned inside the editor frame so scope transitions
                                                                    // never reflow or bounce the editor viewport height).
                                                                    .child(sticky_scroll_bar_view(
                                                                        sticky_scopes_memo,
                                                                        sticky_scroll_enabled,
                                                                        move |line0: u32| {
                                                                            jump_to_line_col(line0, 0);
                                                                        },
                                                                    ))
                                                                    .child(when(
                                                                        move || find_bar.with(|fb| fb.open),
                                                                        move || {
                                                                            let select_all_matches = move || {
                                                                                let fb = find_bar.get_untracked();
                                                                                if fb.query.is_empty() {
                                                                                    return;
                                                                                }
                                                                                let Some(api) = editor_ref.api::<EditorApi>() else {
                                                                                    return;
                                                                                };
                                                                                let src = api.value();
                                                                                let opts = SearchOptions {
                                                                                    mode: if fb.regex {
                                                                                        SearchMode::Regex
                                                                                    } else {
                                                                                        SearchMode::Literal
                                                                                    },
                                                                                    case_sensitivity: if fb.case_sensitive {
                                                                                        CaseSensitivity::Sensitive
                                                                                    } else {
                                                                                        CaseSensitivity::Insensitive
                                                                                    },
                                                                                    word_boundary: if fb.whole_word {
                                                                                        WordBoundary::WholeWord
                                                                                    } else {
                                                                                        WordBoundary::Any
                                                                                    },
                                                                                    ..Default::default()
                                                                                };
                                                                                if let Ok(hits) = find_matches(&src, &fb.query, opts) {
                                                                                    let sels: Vec<EditorSelection> = hits
                                                                                        .into_iter()
                                                                                        .take(500)
                                                                                        .map(|m| {
                                                                                            EditorSelection::new(
                                                                                                byte_offset_to_utf16_pos(&src, m.start),
                                                                                                byte_offset_to_utf16_pos(&src, m.end),
                                                                                            )
                                                                                        })
                                                                                        .collect();
                                                                                    let n = sels.len();
                                                                                    if n > 0 {
                                                                                        api.set_selections(sels);
                                                                                        api.focus();
                                                                                        toast_status.set(SharedString::from(format!(
                                                                                            "Selected {n} match(es)"
                                                                                        )));
                                                                                    }
                                                                                }
                                                                            };
                                                                            let replace_one = move || {
                                                                                let fb = find_bar.get_untracked();
                                                                                if fb.query.is_empty() {
                                                                                    return;
                                                                                }
                                                                                let Some(api) = editor_ref.api::<EditorApi>() else {
                                                                                    return;
                                                                                };
                                                                                if fb.result_current.is_none() {
                                                                                    api.run(EditorCommand::FindNext);
                                                                                }
                                                                                let replacement = if fb.preserve_case && !fb.regex {
                                                                                    apply_preserve_case(
                                                                                        &api.selected_text(),
                                                                                        &fb.replace_text,
                                                                                    )
                                                                                } else {
                                                                                    fb.replace_text.clone()
                                                                                };
                                                                                api.replace(replacement);
                                                                            };
                                                                            let replace_all = move || {
                                                                                let fb = find_bar.get_untracked();
                                                                                if fb.query.is_empty() {
                                                                                    return;
                                                                                }
                                                                                let Some(api) = editor_ref.api::<EditorApi>() else {
                                                                                    return;
                                                                                };
                                                                                if fb.preserve_case && !fb.regex {
                                                                                    let src = api.value();
                                                                                    let opts = SearchOptions {
                                                                                        mode: SearchMode::Literal,
                                                                                        case_sensitivity: if fb.case_sensitive {
                                                                                            CaseSensitivity::Sensitive
                                                                                        } else {
                                                                                            CaseSensitivity::Insensitive
                                                                                        },
                                                                                        word_boundary: if fb.whole_word {
                                                                                        WordBoundary::WholeWord
                                                                                    } else {
                                                                                        WordBoundary::Any
                                                                                    },
                                                                                        ..Default::default()
                                                                                    };
                                                                                    if let Ok(hits) = find_matches(&src, &fb.query, opts) {
                                                                                        let count = hits.len();
                                                                                        if count > 0 {
                                                                                            let edits: Vec<EditorEdit> = hits
                                                                                                .into_iter()
                                                                                                .map(|m| {
                                                                                                    let matched = &src[m.start..m.end];
                                                                                                    let rep = apply_preserve_case(
                                                                                                        matched,
                                                                                                        &fb.replace_text,
                                                                                                    );
                                                                                                    EditorEdit::new(
                                                                                                        EditorRange::new(
                                                                                                            byte_offset_to_utf16_pos(&src, m.start),
                                                                                                            byte_offset_to_utf16_pos(&src, m.end),
                                                                                                        ),
                                                                                                        rep,
                                                                                                    )
                                                                                                })
                                                                                                .collect();
                                                                                            api.edit(edits);
                                                                                            let msg = SharedString::from(format!(
                                                                                                "Replaced {count} occurrence(s)"
                                                                                            ));
                                                                                            toast_status.set(msg.clone());
                                                                                            spawn(async move {
                                                                                                next_frame().await;
                                                                                                toast_status.set(msg);
                                                                                            });
                                                                                        }
                                                                                    }
                                                                                } else {
                                                                                    let res = api.replace_all(fb.replace_text.clone());
                                                                                    let msg = SharedString::from(format!(
                                                                                        "Replaced {} occurrence(s)",
                                                                                        res.count
                                                                                    ));
                                                                                    toast_status.set(msg.clone());
                                                                                    spawn(async move {
                                                                                        next_frame().await;
                                                                                        toast_status.set(msg);
                                                                                    });
                                                                                }
                                                                            };
                                                                            let close_bar = move || {
                                                                                find_bar.update(EditorFindBarState::close);
                                                                                if let Some(api) = editor_ref.api::<EditorApi>() {
                                                                                    api.focus();
                                                                                }
                                                                            };
                                                                            editor_find_bar_view(
                                                                                find_bar,
                                                                                move || dispatch(CommandId::FindNextMatch),
                                                                                move || dispatch(CommandId::FindPrevMatch),
                                                                                select_all_matches,
                                                                                replace_one,
                                                                                replace_all,
                                                                                close_bar,
                                                                            )
                                                                        },
                                                                    ))
                                                                            )
                                                                            .child(minimap_view(
                                                                                minimap_content_memo,
                                                                                minimap_viewport_memo,
                                                                                minimap_enabled,
                                                                                move |line0: u32| {
                                                                                    jump_to_line_col(line0, 0);
                                                                                },
                                                                                move |local_y: f32, widget_h: f32| {
                                                                                    if let Some(api) = editor_ref.api::<EditorApi>() {
                                                                                        let max_y = editor_scroll_max_y.get_untracked();
                                                                                        let vh = editor_viewport_h.get_untracked();
                                                                                        let target_y = centered_minimap_scroll_offset_y(
                                                                                            local_y,
                                                                                            widget_h,
                                                                                            vh,
                                                                                            max_y,
                                                                                        );
                                                                                        let x = editor_scroll_x.get_untracked();
                                                                                        smooth_scroll.update(|st| {
                                                                                            st.cancel_on_external_scroll(target_y, max_y);
                                                                                            st.record_programmatic_scroll(target_y, max_y);
                                                                                        });
                                                                                        api.set_scroll_offset(
                                                                                            nsh_core::geometry::point(px(x), px(target_y)),
                                                                                        );
                                                                                    }
                                                                                },
                                                                                move || dispatch(CommandId::ToggleMinimap),
                                                                            )),
                                                                    )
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
                                            // Draggable Left/Right Splitter between Editor and Preview
                                            .child(when(
                                                move || {
                                                    editor_pane_visible() && preview_pane_visible()
                                                },
                                                move || {
                                                    vertical_resize_handle(
                                                        "preview-resize-handle",
                                                        "Drag left or right to resize editor and preview",
                                                        move || {
                                                            split_drag_start.set(
                                                                preview_split_ratio.get_untracked(),
                                                            );
                                                        },
                                                        move |dx| {
                                                            let total = split_row_width
                                                                .get_untracked()
                                                                .max(320.0);
                                                            let start =
                                                                split_drag_start.get_untracked();
                                                            let next = (start + dx / total)
                                                                .clamp(0.20, 0.80);
                                                            preview_split_ratio.set(next);
                                                        },
                                                    )
                                                },
                                            ))
                                            // Unified Right-Side Tabbed Preview Area (`Ctrl+K V` / `Ctrl+Shift+V`)
                                            // Supports simultaneous Typst & Markdown preview tabs with 0ms switching.
                                            .child(when(
                                                preview_pane_visible,
                                                move || {
                                                    view()
                                                        .min_w(px(0.0))
                                                        .flex_col()
                                                        .style_when(editor_pane_visible, move |s| {
                                                            s.flex_shrink(0.0).w(move || {
                                                                let total = split_row_width
                                                                    .get()
                                                                    .max(480.0);
                                                                let w = (total
                                                                    * (1.0
                                                                        - preview_split_ratio
                                                                            .get()))
                                                                .clamp(
                                                                    220.0,
                                                                    (total - 220.0).max(220.0),
                                                                );
                                                                px(w)
                                                            })
                                                        })
                                                        .style_when(
                                                            move || !editor_pane_visible(),
                                                            |s| s.flex_1(),
                                                        )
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
                                                                    typst_zoom,
                                                                    typst_zoom_f32,
                                                                    smooth_scrolling,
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
                                                                    move |fence_line, new_alias| {
                                                                        let target_id = preview_area
                                                                            .with_untracked(|p| {
                                                                                p.active_source_id
                                                                            });
                                                                        if target_id
                                                                            == active_tab_id
                                                                                .get_untracked()
                                                                        {
                                                                            let current =
                                                                                buffer_text
                                                                                    .get_untracked();
                                                                            let updated = set_markdown_code_block_language(
                                                                                &current,
                                                                                fence_line,
                                                                                &new_alias,
                                                                            );
                                                                            if updated != current {
                                                                                apply_buffer_edit(
                                                                                    updated,
                                                                                    "Updated Markdown code block language",
                                                                                );
                                                                            }
                                                                        } else if let Some(tid) =
                                                                            target_id
                                                                        {
                                                                            let mut changed = false;
                                                                            wb.update(|w| {
                                                                                if let Some(tab) = w
                                                                                    .tabs
                                                                                    .iter_mut()
                                                                                    .find(|t| {
                                                                                        t.id == tid
                                                                                    })
                                                                                {
                                                                                    let updated = set_markdown_code_block_language(
                                                                                        &tab.content,
                                                                                        fence_line,
                                                                                        &new_alias,
                                                                                    );
                                                                                    if updated != tab.content {
                                                                                        tab.content = updated;
                                                                                        tab.dirty = true;
                                                                                        changed = true;
                                                                                    }
                                                                                }
                                                                            });
                                                                            if changed {
                                                                                toast_status.set(
                                                                                    SharedString::from(
                                                                                        "Updated Markdown code block language",
                                                                                    ),
                                                                                );
                                                                            }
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
                                            ))
                                    })
                                    // Collapsible Integrated Terminal Bottom Drawer (`Ctrl+\``)
                                    .child(when(
                                        move || terminal_open.get(),
                                        move || {
                                            let _rev = terminal_rev.get();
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
                                                        .child(icon_view(Icon::Terminal, 15.5))
                                                        .child(
                                                            text("INTEGRATED TERMINAL")
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        )
                                                        .child(view().flex_1())
                                                        .child(close_action_button(
                                                            "Close",
                                                            "Close Integrated Terminal",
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
                                    // Unified Problems, TODOs & References Drawer
                                    .child(when(
                                        move || diagnostics_open.get(),
                                        move || {
                                            diagnostics_drawer_view(
                                                diagnostics_items,
                                                diagnostics_filter,
                                                move |item: DiagnosticsItem| {
                                                    if let Some(fp) = item.file_path {
                                                        let active_path = wb.with_untracked(|w| {
                                                            w.active_tab().and_then(|t| match &t.kind {
                                                                TabKind::File { path: Some(p) } => {
                                                                    Some(PathBuf::from(p))
                                                                }
                                                                _ => None,
                                                            })
                                                        });
                                                        if active_path.as_deref()
                                                            != Some(fp.as_path())
                                                            && fp.is_file()
                                                        {
                                                            let _ = open_local_path(fp);
                                                        }
                                                    }
                                                    jump_to_line_col(
                                                        item.line_1based,
                                                        item.col_1based.saturating_sub(1),
                                                    );
                                                },
                                                refresh_diagnostics_items,
                                                move || diagnostics_open.set(false),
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
                .overflow_hidden()
                .bg(move || theme().sidebar)
                .border_t_1()
                .border_color(move || theme().border)
                // Mode-colored input profile pill (`STANDARD` / `MODAL` / `HYBRID`)
                .child(
                    button()
                        .test_id("input-mode-pill")
                        .accessibility_label("Switch Input Mode (Standard / Modal / Hybrid)")
                        .tooltip(top_tooltip("Switch Input Mode (Standard / Modal / Hybrid)"))
                        .cursor(Cursor::Pointer)
                        .on_press(move || dispatch(CommandId::CycleInputProfile))
                        .px(px(7.0))
                        .py(px(1.5))
                        .flex_shrink(0.0)
                        .rounded(px(4.0))
                        .bg(move || {
                            let t = theme();
                            match input_profile.get() {
                                InputProfile::Standard => t.primary,
                                InputProfile::Modal => t.color("success").unwrap_or(t.primary),
                                InputProfile::Hybrid => t.color("warning").unwrap_or(t.primary),
                            }
                        })
                        .hover(|s| s.opacity(0.9))
                        .active(|s| s.opacity(0.82))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            text(move || match input_profile.get() {
                                InputProfile::Standard => "Standard",
                                InputProfile::Modal => "Modal",
                                InputProfile::Hybrid => "Hybrid",
                            })
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || theme().primary_foreground),
                        ),
                )
                // Clickable Git Branch + Diff Summary Pill (opens Git Fuzzy Picker)
                .child(when(
                    move || git_summary.with(|g| g.branch.is_some()),
                    move || {
                        status_pill(
                            move || {
                                git_summary.with(|g| {
                                    let branch = g.branch.as_deref().unwrap_or("HEAD");
                                    let changes = g.added + g.modified + g.deleted + g.untracked;
                                    if changes == 0 {
                                        format!("git:{branch}")
                                    } else {
                                        format!(
                                            "git:{branch} +{} ~{} -{}",
                                            g.added + g.untracked,
                                            g.modified,
                                            g.deleted
                                        )
                                    }
                                })
                            },
                            "Open Git Changed Files Fuzzy Picker",
                            move || dispatch(CommandId::OpenFuzzyPickerGit),
                        )
                    },
                ))
                // Clickable Problems & TODOs Pill (toggles Diagnostics bottom drawer)
                .child(status_pill(
                    move || {
                        let todos = buffer_todo_count.get();
                        let diag_count = diagnostics_items.with(|list| {
                            list.iter()
                                .filter(|i| {
                                    matches!(
                                        i.severity,
                                        DiagnosticsSeverity::Error | DiagnosticsSeverity::Warning
                                    )
                                })
                                .count()
                        });
                        if diag_count > 0 && todos > 0 {
                            format!("Err: {diag_count} | TODOs: {todos}")
                        } else if diag_count > 0 {
                            format!("Err: {diag_count}")
                        } else if todos > 0 {
                            format!("TODOs: {todos}")
                        } else {
                            "Diag: 0".to_owned()
                        }
                    },
                    "Toggle Problems, TODOs & References Drawer (Ctrl+Alt+T)",
                    move || dispatch(CommandId::ToggleDiagnosticsDrawer),
                ))
                // Auto-Highlight Matching Word Occurrence Count Pill
                .child(when(
                    move || {
                        auto_highlight_word_enabled.get()
                            && word_match_summary.with(|w| w.total_matches >= 2)
                    },
                    move || {
                        pill_badge(move || {
                            word_match_summary.with(|w| {
                                format!("Match {}/{}", w.active_index_1based, w.total_matches)
                            })
                        })
                    },
                ))
                // Big-File Auto-Guard Pill
                .child(when(
                    move || big_file_status.with(|b| b.is_big_file),
                    move || pill_badge("BIG FILE"),
                ))
                // Zen Focus Dimming Pill
                .child(when(
                    move || focus_dim_enabled.get(),
                    move || {
                        status_pill(
                            "Zen",
                            "Disable Zen Focus Paragraph Dimming (Alt+Shift+Z)",
                            move || dispatch(CommandId::ToggleFocusDimMode),
                        )
                    },
                ))
                .child(status_pill("Break", "Toggle Break Mode (Ctrl+.)", move || {
                    dispatch(CommandId::ToggleBreakMode);
                }))
                .child(when(
                    move || prevent_screen_capture.get(),
                    move || {
                        button()
                            .test_id("status-privacy-shield-pill")
                            .accessibility_label(
                                "Privacy Shield Active: Screenshots & Screen Recording Blocked (Click to Disable)",
                            )
                            .tooltip(top_tooltip(
                                "Privacy Shield Active: Click to Disable Screenshot Protection",
                            ))
                            .cursor(Cursor::Pointer)
                            .on_press(move || dispatch(CommandId::ToggleScreenCaptureProtection))
                            .h(px(20.0))
                            .px(px(7.0))
                            .flex_shrink(0.0)
                            .rounded(px(4.0))
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .bg(move || theme().primary)
                            .hover(|s| s.opacity(0.9))
                            .active(|s| s.opacity(0.8))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(icon_view_tinted(Icon::Shield, 14.0, move || {
                                theme().primary_foreground
                            }))
                            .child(
                                text("Privacy Shield")
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().primary_foreground),
                            )
                    },
                ))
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
                    "Term",
                    "Toggle Integrated Terminal (Ctrl+`)",
                    move || dispatch(CommandId::ToggleTerminalDrawer),
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .child(
                            text(move || {
                                let status = toast_status.get();
                                if git_blame_enabled.get()
                                    && (status.is_empty()
                                        || status.as_str() == "Ready"
                                        || status.as_str() == "Edited")
                                {
                                    let line1 = current_cursor_line.get();
                                    let blame_str = active_git_blame.with(|map| {
                                        map.get(&line1).map(|b| {
                                            if b.summary.is_empty() {
                                                format!(
                                                    "{} | {} ({})",
                                                    b.author, b.relative_time, b.commit_short
                                                )
                                            } else {
                                                format!(
                                                    "{}, {}: {}",
                                                    b.author, b.relative_time, b.summary
                                                )
                                            }
                                        })
                                    });
                                    if let Some(b) = blame_str {
                                        return SharedString::from(b);
                                    }
                                }
                                status
                            })
                            .text_xs()
                            .min_w(px(0.0))
                            .truncate()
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
                    move || {
                        typst_symbols_hovered.set(false);
                        typst_symbols_focused.set(false);
                        dispatch(CommandId::TypstPreviewZoomReset);
                    },
                ))
                .child(status_pill(
                    move || {
                        let sel = selection_stats.get();
                        if sel.chars > 0 {
                            format!("Sel: {}w | {}ch", sel.words, sel.chars)
                        } else {
                            doc_metrics.get().status_label()
                        }
                    },
                    "Document & Selection Word Count Summary (Ctrl+Shift+C)",
                    move || dispatch(CommandId::ToggleWordCountSummary),
                ))
                .child(status_pill(
                    move || {
                        let ln = current_cursor_line.get();
                        let col = current_cursor_col.get().saturating_add(1);
                        let total = doc_metrics.get().lines.max(1);
                        let pct = ((usize::try_from(ln).unwrap_or(1) * 100) / total).min(100);
                        format!("Ln {ln}:{col} | {pct}%")
                    },
                    "Go to Line / Column (Ctrl+G)",
                    move || dispatch(CommandId::OpenGoToLine),
                ))
                .child(status_pill(
                    move || active_lang.get(),
                    "Change Language Mode (Ctrl+K M)",
                    move || dispatch(CommandId::ChangeLanguageMode),
                ))
                .child(pill_badge("UTF-8")),
        )
        // 4. Workspace Switcher Dropdown, Edit Workspace & Delete Workspace Dialogs
        .child(workspace_dialogs_overlay(
            wb,
            ws_dialog_state,
            metrics.title_bar_height,
            move |ws_id: WorkspaceId| {
                cx_for_ws_pop.wb.update(|w| w.switch_workspace(ws_id));
                sync_active_tab_into_signals(&cx_for_ws_pop);
            },
            move || dispatch(CommandId::NewWorkspace),
            move |ws_id: WorkspaceId, move_tabs_to_neighbour: bool| {
                if !move_tabs_to_neighbour {
                    let closing_ids: Vec<TabId> = cx_for_ws_pop.wb.with_untracked(|w| {
                        w.tabs
                            .iter()
                            .filter(|t| t.workspace_id == ws_id)
                            .map(|t| t.id)
                            .collect()
                    });
                    for tid in closing_ids {
                        close_preview_tab(tid);
                    }
                    preview_area.update(|p| p.purge_workspace(ws_id));
                }
                let mut deleted = false;
                cx_for_ws_pop.wb.update(|w| {
                    deleted = w.delete_workspace(ws_id, move_tabs_to_neighbour).is_some();
                });
                if deleted {
                    sync_active_tab_into_signals(&cx_for_ws_pop);
                    toast_status.set(SharedString::from(if move_tabs_to_neighbour {
                        "Deleted Workspace (tabs moved)"
                    } else {
                        "Deleted Workspace (tabs closed to Trash)"
                    }));
                }
            },
            close_ws_dialogs,
        ))
        // 4b. Top-Right Resizable Tab List Dropdown (4 Accordion Sections)
        .child(tab_list_dropdown_overlay(
            tab_list_open,
            wb,
            home_open,
            metrics.title_bar_height,
            move || {
                home_open.set(true);
            },
            {
                let cx_tab_list = panel_cx;
                move |ws_id: WorkspaceId, tid: TabId| {
                    home_open.set(false);
                    hex_mode.set(false);
                    cx_tab_list.wb.update(|w| {
                        if w.active_workspace != ws_id {
                            w.switch_workspace(ws_id);
                        }
                    });
                    activate_tab_in_context(&cx_tab_list, tid);
                }
            },
            {
                let cx_tab_close = panel_cx;
                move |tid: TabId| {
                    close_preview_tab(tid);
                    cx_tab_close.wb.update(|w| {
                        w.close_tab(tid);
                    });
                    sync_active_tab_into_signals(&cx_tab_close);
                }
            },
            {
                let cx_tab_dups = panel_cx;
                move || {
                    let dup_ids = cx_tab_dups.wb.with_untracked(duplicate_tab_ids_to_close);
                    let closed_count = dup_ids.len();
                    for tid in &dup_ids {
                        close_preview_tab(*tid);
                    }
                    if !dup_ids.is_empty() {
                        cx_tab_dups.wb.update(|w| {
                            for tid in dup_ids {
                                w.close_tab(tid);
                            }
                        });
                        sync_active_tab_into_signals(&cx_tab_dups);
                        toast_status.set(SharedString::from(format!(
                            "Closed {closed_count} duplicate tab(s)"
                        )));
                    }
                }
            },
            {
                let cx_tab_restore = panel_cx;
                move |trash_idx: usize| {
                    let mut restored = false;
                    cx_tab_restore.wb.update(|w| {
                        restored = w.restore_closed_at(trash_idx);
                    });
                    if restored {
                        home_open.set(false);
                        hex_mode.set(false);
                        sync_active_tab_into_signals(&cx_tab_restore);
                        toast_status.set(SharedString::from("Restored closed tab"));
                    }
                }
            },
            move || tab_list_open.set(false),
        ))
        // 5. Floating Document Word Count & Prose Readability Summary Popover
        .child(when(
            move || summary_open.get(),
            move || {
                view()
                    .absolute()
                    .inset_0()
                    .child(
                        button()
                            .accessibility_label("Dismiss Word Count Summary")
                            .on_press(move || summary_open.set(false))
                            .absolute()
                            .inset_0(),
                    )
                    .child(
                        view()
                            .absolute()
                            .right(px(12.0))
                            .bottom(px(metrics.status_bar_height + 8.0))
                            .w(px(300.0))
                            .p_3()
                            .gap_1()
                            .rounded(px(12.0))
                            .border_curve(nsh_core::element::BorderCurve::Continuous)
                            .shadow_lg()
                            .bg(move || theme().popover)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .pb(px(2.0))
                                    .child(
                                        text("Word Count, Selection & Prose Summary")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().popover_foreground)
                                            .flex_1(),
                                    )
                                    .child(close_x_button(
                                        "Close Word Count Summary (Esc)",
                                        20.0,
                                        11.0,
                                        4.0,
                                        move || summary_open.set(false),
                                    )),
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
                            })),
                    )
            },
        ))
        // 6. Centered 560px Quick Commands Modal (`F2` / `Ctrl+Shift+P`)
        .child(when(
            move || quick_open.get(),
            move || {
                let quick_motion = modal_enter_motion(resolve_motion_mode());
                view()
                    .absolute()
                    .inset_0()
                    .pt(px(72.0))
                    .items_center()
                    .child(
                        button()
                            .accessibility_label("Dismiss Quick Commands")
                            .on_press(move || quick_open.set(false))
                            .absolute()
                            .inset_0(),
                    )
                    .child(
                        view()
                            .bind_motion(&quick_motion)
                            .w(px(560.0))
                            .rounded(px(12.0))
                            .border_curve(nsh_core::element::BorderCurve::Continuous)
                            .shadow_lg()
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
                                        "Command, :42 line jump, = 1920*9/16, emmet: ul>li*3, or sym: alpha...",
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
                                    ))
                                    .child(close_x_button(
                                        "Close Quick Commands (Esc)",
                                        22.0,
                                        12.0,
                                        5.0,
                                        move || quick_open.set(false),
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
                            .child(
                                scroll()
                                    .smooth_wheel(true)
                                    .w_full()
                                    .max_h(px(340.0))
                                    .child(view().flex_col().p_2().pr(px(12.0)).gap_1().child(
                                        each(
                                            move || {
                                                filter_commands(&quick_query.get())
                                                    .into_iter()
                                                    .take(40)
                                                    .collect::<Vec<_>>()
                                            },
                                            |cmd| cmd.title,
                                            move |cmd, _idx| {
                                                let cmd_id = cmd.get_untracked().id;
                                                button()
                                                    .accessibility_label(move || {
                                                        Some(SharedString::from(cmd.with(|c| {
                                                            format!("{}: {}", c.category, c.title)
                                                        })))
                                                    })
                                                    .cursor(Cursor::Pointer)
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
                                                    .active(|s| s.opacity(0.84))
                                                    .focus_visible(|s| {
                                                        s.outline(px(2.0))
                                                            .outline_color(move || theme().ring)
                                                    })
                                                    .child(
                                                        text(move || cmd.get().category)
                                                            .text_xs()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    )
                                                    .child(
                                                        text(move || cmd.get().title)
                                                            .text_sm()
                                                            .text_color(move || {
                                                                theme().popover_foreground
                                                            }),
                                                    )
                                                    .child(view().flex_1())
                                                    .child(when(
                                                        move || !cmd.get().shortcut.is_empty(),
                                                        move || keycap(move || cmd.get().shortcut),
                                                    ))
                                            },
                                        ),
                                    )),
                            ),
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
                    .inset_0()
                    .pt(px(72.0))
                    .items_center()
                    .child(
                        button()
                            .accessibility_label("Dismiss Go to Line")
                            .on_press(move || go_to_line_open.set(false))
                            .absolute()
                            .inset_0(),
                    )
                    .child(
                        view()
                            .w(px(420.0))
                            .p_3()
                            .gap_2()
                            .rounded(px(12.0))
                            .border_curve(nsh_core::element::BorderCurve::Continuous)
                            .shadow_lg()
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
                                    )
                                    .child(close_x_button(
                                        "Close Go to Line (Esc)",
                                        20.0,
                                        11.0,
                                        4.0,
                                        move || go_to_line_open.set(false),
                                    )),
                            )
                            .child(
                                view()
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .bg(move || theme().background)
                                    .focus_within(|s| s.border_color(move || theme().primary))
                                    .flex_row()
                                    .items_center()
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
                            ),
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
        // 7. Resizable Settings Fallback Modal (used when desktop multi-window hosting is unavailable, e.g. headless tests)
        .child(when(
            move || settings_fallback_open.get(),
            move || {
                settings_modal_fallback_view(
                    settings_modal_size,
                    cursor_motion_enabled.get_untracked(),
                    build_settings_body(),
                    close_settings,
                )
            },
        ))
        // 7a-dt. Insert Date, Time & ISO Week Number Picker / Customizer (`Alt+Shift+D`)
        .child(when(
            move || datetime_modal_open.get(),
            move || {
                datetime_modal_view(
                    DateTimeModalState {
                        pattern_input: datetime_pattern_input,
                        custom_label_input: datetime_label_input,
                        tz_mode: datetime_tz_mode,
                        custom_presets: datetime_custom_presets,
                        default_format: datetime_default_format,
                        cursor_motion_enabled,
                    },
                    move |rendered: String| {
                        datetime_modal_open.set(false);
                        insert_snippet_at_caret(rendered.clone(), "Inserted date & time");
                        toast_status.set(SharedString::from(format!("Inserted: {rendered}")));
                    },
                    move |pat: String, tz: TimeZoneMode| {
                        let cleaned = if pat.trim().is_empty() {
                            DEFAULT_DATETIME_FORMAT.to_owned()
                        } else {
                            pat.trim().to_owned()
                        };
                        datetime_default_format.set(cleaned.clone());
                        datetime_tz_mode.set(tz);
                        services.with_mut(|mut s| {
                            s.user_settings.datetime_default_format = cleaned.clone();
                            s.user_settings.datetime_use_utc = tz == TimeZoneMode::Utc;
                            s.persist_user_settings();
                        });
                        toast_status.set(SharedString::from(format!(
                            "Default Date/Time format saved: {cleaned}"
                        )));
                    },
                    move |preset: SavedDateTimePreset| {
                        let label = preset.label.clone();
                        datetime_custom_presets.update(|list| {
                            list.retain(|existing| existing.label != preset.label);
                            list.push(preset);
                        });
                        let updated_list = datetime_custom_presets.get_untracked();
                        services.with_mut(|mut s| {
                            s.user_settings.datetime_custom_presets = updated_list;
                            s.persist_user_settings();
                        });
                        toast_status
                            .set(SharedString::from(format!("Saved custom preset: {label}")));
                    },
                    move |idx: usize| {
                        datetime_custom_presets.update(|list| {
                            if idx < list.len() {
                                list.remove(idx);
                            }
                        });
                        let updated_list = datetime_custom_presets.get_untracked();
                        services.with_mut(|mut s| {
                            s.user_settings.datetime_custom_presets = updated_list;
                            s.persist_user_settings();
                        });
                        toast_status.set(SharedString::from("Removed custom Date/Time preset"));
                    },
                    move || datetime_modal_open.set(false),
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
        // 7a2. Tinymist Interactive Scrollable Typst Hover Widget
        .child(when(
            move || hover_card.with(|h| h.open),
            move || {
                typst_hover_widget(hover_card, root_viewport_size, move |action| match action {
                    TypstHoverAction::GoToDefinition { line, col } => {
                        hover_card.update(|h| {
                            h.open = false;
                            h.pinned = false;
                            h.pointer_inside = false;
                            h.resizing = false;
                            h.selecting_text = false;
                        });
                        run_go_to_definition_at(line, col);
                    }
                    TypstHoverAction::PeekDefinition { line, col } => {
                        hover_card.update(|h| {
                            h.open = false;
                            h.pinned = false;
                            h.pointer_inside = false;
                            h.resizing = false;
                            h.selecting_text = false;
                        });
                        if let Some(api) = editor_ref.api::<EditorApi>() {
                            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                                line, col,
                            ))]);
                        }
                        dispatch(CommandId::PeekDefinition);
                    }
                    TypstHoverAction::FindReferences { line, col } => {
                        hover_card.update(|h| {
                            h.open = false;
                            h.pinned = false;
                            h.pointer_inside = false;
                            h.resizing = false;
                            h.selecting_text = false;
                        });
                        if let Some(api) = editor_ref.api::<EditorApi>() {
                            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                                line, col,
                            ))]);
                        }
                        dispatch(CommandId::TypstFindReferences);
                    }
                    TypstHoverAction::CopyText { text, label } => {
                        spawn(async move {
                            let _ = set_clipboard_text(text).await;
                        });
                        toast_status.set(SharedString::from(format!("Copied {label}")));
                    }
                    TypstHoverAction::InsertExample(example) => {
                        if !hover_card.with_untracked(|h| h.pinned) {
                            hover_card.update(|h| {
                                h.open = false;
                                h.pointer_inside = false;
                                h.resizing = false;
                                h.selecting_text = false;
                            });
                        }
                        insert_snippet_at_caret(example, "Inserted Typst hover example");
                    }
                    TypstHoverAction::ReplaceRange {
                        start_byte,
                        end_byte,
                        replacement,
                        label,
                    } => {
                        let updated_src = if let Some(api) = editor_ref.api::<EditorApi>() {
                            let cur = api.value();
                            let clamped_start = start_byte.min(cur.len());
                            let clamped_end = end_byte.min(cur.len()).max(clamped_start);
                            let range = EditorRange::new(
                                byte_offset_to_utf16_pos(&cur, clamped_start),
                                byte_offset_to_utf16_pos(&cur, clamped_end),
                            );
                            api.edit(vec![EditorEdit::new(range, replacement.clone())]);
                            let updated = api.value();
                            let new_caret_b =
                                (clamped_start + replacement.len()).min(updated.len());
                            let new_pos = byte_offset_to_utf16_pos(&updated, new_caret_b);
                            api.set_selections(vec![EditorSelection::caret(new_pos)]);
                            api.focus();
                            on_editor_text_changed(updated.clone(), "Updated Typst package");
                            updated
                        } else {
                            let mut next = buffer_text.get_untracked();
                            let clamped_start = start_byte.min(next.len());
                            let clamped_end = end_byte.min(next.len()).max(clamped_start);
                            if next.is_char_boundary(clamped_start)
                                && next.is_char_boundary(clamped_end)
                            {
                                next.replace_range(clamped_start..clamped_end, &replacement);
                                on_editor_text_changed(next.clone(), "Updated Typst package");
                            }
                            next
                        };
                        toast_status.set(SharedString::from(label));
                        if let Some(refreshed) =
                            inspect_package_spec_at_cursor(&updated_src, start_byte)
                        {
                            let md = format_package_hover_markdown(&refreshed);
                            hover_card.update(|h| {
                                h.symbol_name =
                                    format!("@{}/{}", refreshed.namespace, refreshed.name);
                                h.symbol_kind = "Package".to_owned();
                                h.info = LspHoverInfo {
                                    contents: md.clone(),
                                    markdown: md,
                                    periscope_svg_uri: None,
                                    range_start_line: Some(h.source_line),
                                    range_end_line: Some(h.source_line),
                                };
                                h.package_info = Some(refreshed);
                            });
                        }
                    }
                    TypstHoverAction::OpenExternalUrl(url) => {
                        on_open_external_url(url);
                    }
                    TypstHoverAction::Close => {
                        hover_card.update(|h| {
                            h.open = false;
                            h.pinned = false;
                            h.pointer_inside = false;
                            h.resizing = false;
                            h.selecting_text = false;
                            h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
                        });
                    }
                })
            },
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
        // 7a5b. Flash Jump Floating Overlay Bar (`Alt+J`)
        .child(when(
            move || flash_state.with(|f| f.active),
            move || {
                let flash_motion = modal_enter_motion(resolve_motion_mode());
                effect(move || {
                    let q = flash_query.get();
                    let cur0 = current_cursor_line.get_untracked().saturating_sub(1);
                    let vis_start = cur0.saturating_sub(40);
                    let vis_end = cur0.saturating_add(60);
                    let src = buffer_text.get_untracked();
                    flash_state.update(|st| {
                        st.query = q;
                        st.update_matches(&src, vis_start, vis_end);
                    });
                });
                view()
                    .bind_motion(&flash_motion)
                    .test_id("flash-jump-bar")
                    .absolute()
                    .top(px(metrics.title_bar_height + 44.0))
                    .right(px(24.0))
                    .w(px(340.0))
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(move || theme().popover)
                    .border_1()
                    .border_color(move || theme().primary)
                    .flex_col()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(icon_view(Icon::Zap, 13.0))
                            .child(
                                text("Flash Jump")
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().popover_foreground),
                            )
                            .child(pill_badge(move || {
                                flash_state.with(|f| format!("{} hits", f.matches.len()))
                            }))
                            .child(view().flex_1())
                            .child(close_action_button(
                                "Esc",
                                "Close Flash Jump (Esc)",
                                move || {
                                    flash_state.update(FlashJumpState::close);
                                    flash_query.set(String::new());
                                },
                            )),
                    )
                    .child(
                        view()
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(move || theme().input)
                            .bg(move || theme().background)
                            .child(search_input_with_focus(
                                "Type jump target (Enter = first hit)...",
                                flash_query,
                                true,
                                move |_: &str| {
                                    let first =
                                        flash_state.with_untracked(|f| f.matches.first().copied());
                                    if let Some(m) = first {
                                        flash_state.update(FlashJumpState::close);
                                        flash_query.set(String::new());
                                        jump_to_line_col(m.line.saturating_add(1), m.col_utf16);
                                        toast_status.set(SharedString::from(format!(
                                            "Flash jumped to line {}",
                                            m.line.saturating_add(1)
                                        )));
                                    }
                                },
                            )),
                    )
                    .child(when(
                        move || flash_state.with(|f| !f.matches.is_empty()),
                        move || {
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_1()
                                .child(each(
                                    move || {
                                        flash_state.with(|f| {
                                            f.matches.iter().take(12).copied().collect::<Vec<_>>()
                                        })
                                    },
                                    |m| format!("{}:{}:{}", m.label, m.line, m.col_utf16),
                                    move |m_sig, _| {
                                        let m = m_sig.get_untracked();
                                        let lbl = format!(
                                            "[{}] L{}",
                                            m.label.to_ascii_uppercase(),
                                            m.line.saturating_add(1)
                                        );
                                        button()
                                            .accessibility_label(format!(
                                                "Jump to Flash match {} on line {}",
                                                m.label,
                                                m.line.saturating_add(1)
                                            ))
                                            .on_press(move || {
                                                flash_state.update(FlashJumpState::close);
                                                flash_query.set(String::new());
                                                jump_to_line_col(
                                                    m.line.saturating_add(1),
                                                    m.col_utf16,
                                                );
                                                toast_status.set(SharedString::from(format!(
                                                    "Flash jumped to line {}",
                                                    m.line.saturating_add(1)
                                                )));
                                            })
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .bg(move || theme().primary)
                                            .hover(|s| s.opacity(0.88))
                                            .child(
                                                text(lbl)
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(move || theme().primary_foreground),
                                            )
                                    },
                                ))
                        },
                    ))
            },
        ))
        // 7a5c. Split-Preview Fuzzy Picker Modal (`Alt+P`)
        .child(when(
            move || fuzzy_picker.with(|f| f.open),
            move || {
                let cx_picker = panel_cx;
                fuzzy_picker_modal_view(
                    fuzzy_picker,
                    fuzzy_picker_query,
                    move |tab: FuzzyPickerTab| {
                        let q = fuzzy_picker.with_untracked(|s| s.query.clone());
                        populate_fuzzy_picker(tab, q);
                    },
                    move |q: String| {
                        let tab = fuzzy_picker.with_untracked(|s| s.tab);
                        populate_fuzzy_picker(tab, q);
                    },
                    update_fuzzy_picker_preview,
                    move |entry: FuzzyPickerEntry| {
                        fuzzy_picker.update(|s| s.open = false);
                        home_open.set(false);
                        hex_mode.set(false);
                        if let Some(tid) = entry.tab_id {
                            activate_tab_in_context(&cx_picker, TabId(tid));
                        } else if let Some(fp) = entry.file_path {
                            let _ = open_local_path(fp);
                        }
                        if entry.line_1based > 0 {
                            jump_to_line_col(
                                u32::try_from(entry.line_1based).unwrap_or(1),
                                0,
                            );
                        }
                    },
                    move || fuzzy_picker.update(|s| s.open = false),
                )
            },
        ))
        // 7a5d. Workspace Search & Replace Modal (`Ctrl+Shift+R`)
        .child(when(
            move || workspace_replace.with(|g| g.open),
            move || {
                workspace_replace_modal_view(
                    workspace_replace,
                    replace_find_pattern,
                    replace_with_text,
                    replace_include_globs,
                    replace_exclude_globs,
                    run_workspace_replace_preview,
                    run_workspace_replace_apply,
                    move |path: PathBuf, line_1based: usize| {
                        workspace_replace.update(|g| g.open = false);
                        home_open.set(false);
                        hex_mode.set(false);
                        if path.is_file() {
                            let _ = open_local_path(path);
                        }
                        if line_1based > 0 {
                            jump_to_line_col(u32::try_from(line_1based).unwrap_or(1), 0);
                        }
                    },
                    move || workspace_replace.update(|g| g.open = false),
                )
            },
        ))
        // 7a5e. Interactive Side-by-Side Split Diff Modal (`Ctrl+Alt+V`)
        .child(when(
            move || split_diff_modal.with(|s| s.open),
            move || {
                split_diff_modal_view(split_diff_modal, move |act: SplitDiffAction| match act {
                    SplitDiffAction::SelectSource(src) => open_split_diff_for(src, None),
                    SplitDiffAction::SelectOtherTab(tid) => {
                        split_diff_modal.update(|s| s.selected_other_tab = Some(tid));
                        open_split_diff_for(SplitDiffSource::OtherTab, None);
                    }
                    SplitDiffAction::PrevHunk => {
                        split_diff_modal.update(|s| {
                            let n = s.doc.hunk_row_indices.len();
                            if n > 0 {
                                s.active_hunk = if s.active_hunk == 0 {
                                    n - 1
                                } else {
                                    s.active_hunk - 1
                                };
                            }
                        });
                    }
                    SplitDiffAction::NextHunk => {
                        split_diff_modal.update(|s| {
                            let n = s.doc.hunk_row_indices.len();
                            if n > 0 {
                                s.active_hunk = (s.active_hunk + 1) % n;
                            }
                        });
                    }
                    SplitDiffAction::SwapSides => {
                        split_diff_modal.update(|s| {
                            let left_t = s.doc.right_title.clone();
                            let right_t = s.doc.left_title.clone();
                            let left_body: String = s
                                .doc
                                .rows
                                .iter()
                                .filter(|r| r.right_line.is_some())
                                .map(|r| r.right_text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            let right_body: String = s
                                .doc
                                .rows
                                .iter()
                                .filter(|r| r.left_line.is_some())
                                .map(|r| r.left_text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            s.doc = compute_split_diff(left_t, &left_body, right_t, &right_body);
                            s.active_hunk = 0;
                        });
                    }
                    SplitDiffAction::ApplyLeftToRight => {
                        let restored: String = split_diff_modal.with_untracked(|s| {
                            s.doc
                                .rows
                                .iter()
                                .filter(|r| r.left_line.is_some())
                                .map(|r| r.left_text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                        split_diff_modal.update(|s| s.open = false);
                        apply_buffer_edit(restored, "Restored left diff side into buffer");
                    }
                    SplitDiffAction::Close => {
                        split_diff_modal.update(|s| s.open = false);
                    }
                })
            },
        ))
        // 7a5f. Automatic Local History & Unified Git File Timeline (`Alt+Shift+Y`)
        .child(when(
            move || timeline_modal.with(|t| t.open),
            move || {
                timeline_modal_view(timeline_modal, move |act: TimelineAction| match act {
                    TimelineAction::SelectEntry(idx) => {
                        let preview = timeline_modal.with_untracked(|t| {
                            let filtered = t.filtered_entries();
                            filtered
                                .get(idx)
                                .and_then(|(_, e)| load_timeline_entry_content(e, &t.file_key))
                                .unwrap_or_default()
                        });
                        timeline_modal.update(|t| {
                            t.selected_idx = idx;
                            t.preview_excerpt = preview;
                        });
                    }
                    TimelineAction::SetFilter(filter) => {
                        let preview = timeline_modal.with_untracked(|t| {
                            let first = t
                                .entries
                                .iter()
                                .find(|e| filter.is_none() || Some(e.source) == filter);
                            first
                                .and_then(|e| load_timeline_entry_content(e, &t.file_key))
                                .unwrap_or_default()
                        });
                        timeline_modal.update(|t| {
                            t.filter_source = filter;
                            t.selected_idx = 0;
                            t.preview_excerpt = preview;
                        });
                    }
                    TimelineAction::SaveCheckpointNow => {
                        let (_, _, file_key) = resolve_active_file_info();
                        let ws_root = services.with(|s| s.workspace_root.clone());
                        let store = LocalHistoryStore::new(&ws_root);
                        let cur = buffer_text.get_untracked();
                        match store.record_snapshot(&file_key, "Manual Checkpoint", &cur) {
                            Ok(Some(_)) => {
                                open_file_timeline();
                                toast_status.set(SharedString::from("Saved Local History checkpoint"));
                            }
                            Ok(None) => {
                                toast_status.set(SharedString::from("Buffer matches latest checkpoint"));
                            }
                            Err(err) => {
                                toast_status.set(SharedString::from(format!("Checkpoint failed: {err}")));
                            }
                        }
                    }
                    TimelineAction::CompareSelectedInSplitDiff => {
                        let selected = timeline_modal.with_untracked(|t| {
                            t.selected_entry().map(|e| {
                                let content = load_timeline_entry_content(e, &t.file_key)
                                    .unwrap_or_default();
                                (format!("{} | {}", e.title, e.timestamp_display), content)
                            })
                        });
                        if let Some((title, content)) = selected {
                            timeline_modal.update(|t| t.open = false);
                            open_split_diff_for(SplitDiffSource::SavedDisk, Some((title, content)));
                        }
                    }
                    TimelineAction::RestoreSelected => {
                        let content = timeline_modal.with_untracked(|t| {
                            t.selected_entry()
                                .and_then(|e| load_timeline_entry_content(e, &t.file_key))
                        });
                        if let Some(restored) = content {
                            timeline_modal.update(|t| t.open = false);
                            apply_buffer_edit(restored, "Restored version from File Timeline");
                        }
                    }
                    TimelineAction::DeleteLocalSnapshot(sid) => {
                        let file_key = timeline_modal.with_untracked(|t| t.file_key.clone());
                        let ws_root = services.with(|s| s.workspace_root.clone());
                        let store = LocalHistoryStore::new(&ws_root);
                        let _ = store.delete_snapshot(&file_key, sid);
                        open_file_timeline();
                        toast_status.set(SharedString::from("Deleted local history snapshot"));
                    }
                    TimelineAction::Close => {
                        timeline_modal.update(|t| t.open = false);
                    }
                })
            },
        ))
        // 7a5g. Universal Project Color Palette (`Alt+Shift+V`)
        .child(when(
            move || project_palette_modal.with(|p| p.open),
            move || {
                project_palette_modal_view(
                    project_palette_modal,
                    move |act: ProjectPaletteAction| match act {
                        ProjectPaletteAction::CopyHex(hex) => {
                            drop(set_clipboard_text(hex.clone()));
                            toast_status.set(SharedString::from(format!("Copied color {hex}")));
                        }
                        ProjectPaletteAction::CopyRgb(rgba) => {
                            let s = rgba.to_rgb_string();
                            drop(set_clipboard_text(s.clone()));
                            toast_status.set(SharedString::from(format!("Copied color {s}")));
                        }
                        ProjectPaletteAction::JumpToSample { file, line_0 } => {
                            project_palette_modal.update(|p| p.open = false);
                            let ws_root = services.with(|s| s.workspace_root.clone());
                            let candidate = ws_root.join(&file);
                            if candidate.is_file() {
                                let _ = open_local_path(candidate);
                            }
                            jump_to_line_col(line_0 + 1, 0);
                        }
                        ProjectPaletteAction::Close => {
                            project_palette_modal.update(|p| p.open = false);
                        }
                    },
                )
            },
        ))
        // 7a5h. Editable Multibuffer Modal (`Ctrl+Alt+G`)
        .child(when(
            move || multibuffer_modal.with(|m| m.open),
            move || {
                multibuffer_modal_view(
                    multibuffer_modal,
                    move |act: MultibufferAction| match act {
                        MultibufferAction::SwitchSource(src) => open_multibuffer(src),
                        MultibufferAction::UpdateExcerptText { id, text } => {
                            multibuffer_modal.update(|m| m.update_excerpt_text(id, text));
                        }
                        MultibufferAction::RevertExcerpt(id) => {
                            multibuffer_modal.update(|m| m.revert_excerpt(id));
                        }
                        MultibufferAction::SaveAllDirty => {
                            let excerpts = multibuffer_modal.with_untracked(|m| m.excerpts.clone());
                            match save_dirty_multibuffer_excerpts(&excerpts) {
                                Ok(updated_files) => {
                                    let count = updated_files.len();
                                    let active_path = resolve_active_file_info().0;
                                    for (path, new_content) in updated_files {
                                        if active_path.as_deref() == Some(path.as_path()) {
                                            apply_buffer_edit(
                                                new_content.clone(),
                                                "Synced multibuffer edit",
                                            );
                                        }
                                        wb.update(|w| {
                                            for tab in &mut w.tabs {
                                                if matches!(&tab.kind, TabKind::File { path: Some(p) } if std::path::Path::new(p) == path.as_path())
                                                {
                                                    tab.content = new_content.clone();
                                                    tab.dirty = false;
                                                }
                                            }
                                        });
                                    }
                                    multibuffer_modal.update(|m| {
                                        for ex in &mut m.excerpts {
                                            ex.original_text = ex.edited_text.clone();
                                        }
                                    });
                                    toast_status.set(SharedString::from(format!(
                                        "Saved Multibuffer edits across {count} file(s)"
                                    )));
                                }
                                Err(err) => {
                                    toast_status.set(SharedString::from(format!(
                                        "Multibuffer save failed: {err}"
                                    )));
                                }
                            }
                        }
                        MultibufferAction::JumpToFile { path, line_0 } => {
                            multibuffer_modal.update(|m| m.open = false);
                            if path.is_file() {
                                let _ = open_local_path(path);
                            }
                            jump_to_line_col(line_0 + 1, 0);
                        }
                        MultibufferAction::Close => {
                            multibuffer_modal.update(|m| m.open = false);
                        }
                    },
                )
            },
        ))
        // 7a5i. Inline Peek Definition Overlay (`Alt+F12`)
        .child(when(
            move || peek_definition_state.with(|p| p.open),
            move || {
                peek_definition_view(
                    peek_definition_state,
                    move |act: PeekAction| match act {
                        PeekAction::SelectLocation(idx) => {
                            peek_definition_state.update(|p| p.selected_idx = idx);
                        }
                        PeekAction::OpenInEditor(idx) => {
                            let loc = peek_definition_state
                                .with_untracked(|p| p.locations.get(idx).cloned());
                            peek_definition_state.update(|p| p.open = false);
                            if let Some(loc) = loc {
                                if let Some(path) = loc.file_path
                                    && path.is_file()
                                {
                                    let _ = open_local_path(path);
                                }
                                jump_to_line_col(loc.line_0 + 1, loc.col_0);
                            }
                        }
                        PeekAction::Close => {
                            peek_definition_state.update(|p| p.open = false);
                        }
                    },
                )
            },
        ))
        // 7a5j. Workspace Tasks (`tasks.json`) & Auto-Detected Runnables Modal (`Ctrl+Alt+R`)
        .child(when(
            move || tasks_modal.with(|t| t.open),
            move || {
                tasks_modal_view(tasks_modal, move |act: TasksModalAction| match act {
                    TasksModalAction::SetQuery(q) => {
                        tasks_modal.update(|t| {
                            t.query = q;
                            t.selected_idx = 0;
                        });
                    }
                    TasksModalAction::RunTask(task) => execute_workspace_task(task),
                    TasksModalAction::RefreshTasks => open_tasks_runner(),
                    TasksModalAction::Close => {
                        tasks_modal.update(|t| t.open = false);
                    }
                })
            },
        ))
        // 7a5k. Click / `Ctrl+.` Spell Quick-Fix Popover
        .child(when(
            move || spell_quick_fix.with(|s| s.open),
            move || {
                spell_quick_fix_popover_view(
                    spell_quick_fix,
                    move |act: SpellQuickFixAction| {
                        spell_quick_fix.update(|s| s.open = false);
                        match act {
                            SpellQuickFixAction::Replace { issue, replacement } => {
                                replace_spell_issue(issue, replacement);
                            }
                            SpellQuickFixAction::AddToDictionary(word) => {
                                add_word_to_dict(word);
                            }
                            SpellQuickFixAction::IgnoreForSession(word) => {
                                ignore_word_session(word);
                            }
                            SpellQuickFixAction::NextIssue => {
                                dispatch(CommandId::NextSpellIssue);
                            }
                            SpellQuickFixAction::Close => {}
                        }
                    },
                )
            },
        ))
        // 7a6. Detached Pop-Out Typst Preview Window (Multi-Monitor Support)
        .child(
            desktop_window()
                .open(move || preview_popout_open.get())
                .title("Ecclesia | Typst Live Preview")
                .on_close_press(move |_| preview_popout_open.set(false))
                .on_open_change(move |ev| {
                    if ev.open {
                        refresh_open_window_icons();
                        let _ = refresh_open_window_privacy_shield();
                    } else {
                        preview_popout_open.set(false);
                    }
                })
                .content(move || {
                    spawn(async move {
                        next_frame().await;
                        refresh_open_window_icons();
                        let _ = refresh_open_window_privacy_shield();
                    });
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
                .title("Ecclesia | Presentation Speaker Notes")
                .on_close_press(move |_| {
                    presentation_state.update(|p| p.speaker_open = false);
                })
                .on_open_change(move |ev| {
                    if ev.open {
                        refresh_open_window_icons();
                        let _ = refresh_open_window_privacy_shield();
                    } else {
                        presentation_state.update(|p| p.speaker_open = false);
                    }
                })
                .content(move || {
                    spawn(async move {
                        next_frame().await;
                        refresh_open_window_icons();
                        let _ = refresh_open_window_privacy_shield();
                    });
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
        // 7b. Typst Command & Package Autocomplete + Live Documentation Popup (`Ctrl+Space`)
        .child(when(
            move || typst_assist.with(|a| a.open),
            move || {
                typst_assist_popup(
                    typst_assist,
                    move |acceptance: TypstAssistAcceptance| {
                        if !acceptance.keep_open {
                            typst_assist.update(|a| {
                                a.open = false;
                                a.package_ctx = None;
                            });
                        }
                        if let Some((start_b, end_b)) = acceptance.replace_range_bytes {
                            if let Some(api) = editor_ref.api::<EditorApi>() {
                                let cur = api.value();
                                let clamped_start = start_b.min(cur.len());
                                let clamped_end = end_b.min(cur.len()).max(clamped_start);
                                let range = EditorRange::new(
                                    byte_offset_to_utf16_pos(&cur, clamped_start),
                                    byte_offset_to_utf16_pos(&cur, clamped_end),
                                );
                                api.edit(vec![EditorEdit::new(
                                    range,
                                    acceptance.insert_text.clone(),
                                )]);
                                let updated = api.value();
                                let new_caret_b = (clamped_start + acceptance.insert_text.len())
                                    .min(updated.len());
                                let new_pos = byte_offset_to_utf16_pos(&updated, new_caret_b);
                                api.set_selections(vec![EditorSelection::caret(new_pos)]);
                                api.focus();
                                on_editor_text_changed(updated, "Inserted Typst package");
                            } else {
                                let mut next = buffer_text.get_untracked();
                                let clamped_start = start_b.min(next.len());
                                let clamped_end = end_b.min(next.len()).max(clamped_start);
                                next.replace_range(
                                    clamped_start..clamped_end,
                                    &acceptance.insert_text,
                                );
                                apply_buffer_edit(next, "Inserted Typst package");
                            }
                            if acceptance.keep_open {
                                open_or_refresh_typst_assist(true);
                            }
                        } else {
                            insert_snippet_at_caret(
                                acceptance.insert_text,
                                "Inserted Typst command",
                            );
                        }
                    },
                    move || {
                        typst_assist.update(|a| {
                            a.open = false;
                            a.package_ctx = None;
                        });
                    },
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
                        text("Break Mode: Take a breath")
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
        ));

    wrap_with_cross_platform_ui_scale(ui_zoom_pct, ui_font_size_px, shell_root)
}

/// Resolves the distinctive filetype SVG icon shown to the left of an opened file tab title.
fn tab_file_type_icon(tab: &crate::workbench::EditorTab) -> FileTypeIcon {
    match &tab.kind {
        TabKind::File { path: Some(p) } => FileTypeIcon::from_filename(p.as_str()),
        TabKind::File { path: None } => FileTypeIcon::from_filename(&tab.title),
        TabKind::BufferNote { .. } => FileTypeIcon::Note,
        TabKind::TypstPreview { .. } => FileTypeIcon::Typst,
        TabKind::HexInspector => FileTypeIcon::Code,
        TabKind::DirectoryBuffer { .. } => FileTypeIcon::Config,
    }
}

/// Cross-platform UI scale wrapper:
/// - On Windows (`platform_handles_native_ui_zoom() == true`), `nsh-platform-windows` scales the
///   window DPI natively so this returns `inner` with zero transform overhead.
/// - On macOS & Linux, wraps `inner` in an inverse-sized top-left-anchored GPU `scale(...)` layer
///   so live `50%..=300%` Interface Scale works immediately across all three desktop platforms.
fn wrap_with_cross_platform_ui_scale(
    ui_zoom_pct: Signal<u16>,
    ui_font_size_px: Signal<u16>,
    inner: impl IntoElement,
) -> AnyElement {
    if platform_handles_native_ui_zoom() {
        return inner.into_element();
    }
    view()
        .flex_1()
        .size_full()
        .overflow_hidden()
        .child(
            view()
                .w(move || {
                    relative(
                        1.0 / cross_platform_fallback_scale(
                            ui_zoom_pct.get(),
                            ui_font_size_px.get(),
                        ),
                    )
                })
                .h(move || {
                    relative(
                        1.0 / cross_platform_fallback_scale(
                            ui_zoom_pct.get(),
                            ui_font_size_px.get(),
                        ),
                    )
                })
                .transform_origin(nsh_core::TransformOrigin {
                    x: px(0.0).into(),
                    y: px(0.0).into(),
                    z: Points::ZERO,
                })
                .scale(move || {
                    cross_platform_fallback_scale(ui_zoom_pct.get(), ui_font_size_px.get())
                })
                .child(inner),
        )
        .into_element()
}

#[derive(Clone, Copy)]
struct RailIconStyleSignals {
    pack: Signal<RailIconPack>,
    sync_theme: Signal<bool>,
    family_idx: Signal<usize>,
    size_px: Signal<u16>,
}

/// Semantic color tone for numeric live badge overlays on the Left Activity Rail.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RailBadgeTone {
    /// Theme primary accent badge (e.g. Git changed file count).
    Primary,
    /// Theme destructive badge (e.g. live compiler/LSP diagnostics count).
    Destructive,
}

fn rail_divider() -> impl IntoElement {
    view()
        .w(px(22.0))
        .h(px(1.0))
        .my(px(4.0))
        .rounded_full()
        .bg(move || theme().border.opacity(0.75))
}

/// Dedicated left-sidebar quick toggle placed right above Settings to switch Privacy Shield
/// (prevent screenshots & screen recording) ON or OFF with one click.
fn rail_privacy_shield_button(
    active_sig: Signal<bool>,
    style: RailIconStyleSignals,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let active = move || active_sig.get();
    let icon_size_px = move || f32::from(style.size_px.get()).clamp(14.0, 32.0);
    let box_size_px = move || (icon_size_px() + 12.0).clamp(32.0, 46.0);

    view()
        .w_full()
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .child(
            view()
                .absolute()
                .pointer_events(PointerEvents::None)
                .left(px(1.0))
                .top(move || px(((box_size_px() - 20.0) * 0.5).max(2.0)))
                .child(ecclesia_ui::controls::left_accent_bar(active, 20.0)),
        )
        .child(
            button()
                .test_id("rail-privacy-shield-btn")
                .on_press(on_press)
                .accessibility_label(
                    "Toggle Privacy Shield (Prevent Screenshots & Screen Recording)",
                )
                .tooltip(right_tooltip(
                    "Privacy Shield: Toggle Screenshot & Screen Recording Protection (Ctrl+Shift+Alt+P)",
                ))
                .cursor(Cursor::Pointer)
                .selected(active)
                .w(move || px(box_size_px()))
                .h(move || px(box_size_px()))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .border_curve(nsh_core::element::BorderCurve::Continuous)
                .style_when(active, |s| {
                    s.bg(move || theme().primary.opacity(0.18))
                        .border_1()
                        .border_color(move || theme().primary)
                })
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .active(|s| s.opacity(0.82))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_sized(Icon::Shield, icon_size_px)),
        )
}

fn rail_pack_icon_button(
    icon: RailIcon,
    style: RailIconStyleSignals,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    rail_pack_icon_button_with_badge(
        icon,
        style,
        a11y_label,
        selected,
        move || 0usize,
        RailBadgeTone::Primary,
        on_press,
    )
}

fn rail_pack_icon_button_with_badge(
    icon: RailIcon,
    style: RailIconStyleSignals,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    badge_count: impl Fn() -> usize + Copy + 'static,
    badge_tone: RailBadgeTone,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let icon_size_px = move || f32::from(style.size_px.get()).clamp(14.0, 32.0);
    let box_size_px = move || (icon_size_px() + 12.0).clamp(32.0, 46.0);

    view()
        .w_full()
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .child(
            view()
                .absolute()
                .pointer_events(PointerEvents::None)
                .left(px(1.0))
                .top(move || px(((box_size_px() - 20.0) * 0.5).max(2.0)))
                .child(ecclesia_ui::controls::left_accent_bar(selected, 20.0)),
        )
        .child(
            button()
                .on_press(on_press)
                .accessibility_label(a11y_label)
                .tooltip(right_tooltip(a11y_label))
                .cursor(Cursor::Pointer)
                .selected(selected)
                .w(move || px(box_size_px()))
                .h(move || px(box_size_px()))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .border_curve(nsh_core::element::BorderCurve::Continuous)
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .selected_style(|s| s.bg(move || theme().sidebar_accent))
                .active(|s| s.opacity(0.82))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(rail_icon_view_themed(
                    icon,
                    move || style.pack.get(),
                    move || style.sync_theme.get(),
                    move || style.family_idx.get(),
                    icon_size_px,
                    move || theme().foreground,
                ))
                .child(when(
                    move || badge_count() > 0,
                    move || {
                        view()
                            .absolute()
                            .pointer_events(PointerEvents::None)
                            .right(px(1.0))
                            .bottom(px(1.0))
                            .min_w(px(14.0))
                            .h(px(14.0))
                            .px(px(3.5))
                            .rounded(px(7.0))
                            .border_curve(nsh_core::element::BorderCurve::Continuous)
                            .border_1()
                            .border_color(move || theme().sidebar)
                            .items_center()
                            .justify_center()
                            .bg(move || match badge_tone {
                                RailBadgeTone::Primary => theme().primary,
                                RailBadgeTone::Destructive => theme().destructive,
                            })
                            .child(
                                text(move || {
                                    let n = badge_count();
                                    if n > 99 {
                                        "99+".to_owned()
                                    } else {
                                        n.to_string()
                                    }
                                })
                                .text_size(px(8.5))
                                .font_weight(FontWeight::BOLD)
                                .tabular_nums()
                                .text_color(move || {
                                    match badge_tone {
                                        RailBadgeTone::Primary => theme().primary_foreground,
                                        RailBadgeTone::Destructive => theme()
                                            .color("destructive-foreground")
                                            .unwrap_or_else(|| theme().primary_foreground),
                                    }
                                }),
                            )
                    },
                )),
        )
}

fn rail_button(
    active: Signal<Option<SidePanel>>,
    panel: SidePanel,
    icon: RailIcon,
    style: RailIconStyleSignals,
) -> impl IntoElement {
    rail_button_with_badge(
        active,
        panel,
        icon,
        style,
        move || 0usize,
        RailBadgeTone::Primary,
    )
}

fn rail_button_with_badge(
    active: Signal<Option<SidePanel>>,
    panel: SidePanel,
    icon: RailIcon,
    style: RailIconStyleSignals,
    badge_count: impl Fn() -> usize + Copy + 'static,
    badge_tone: RailBadgeTone,
) -> impl IntoElement {
    rail_pack_icon_button_with_badge(
        icon,
        style,
        panel.label(),
        move || active.get() == Some(panel),
        badge_count,
        badge_tone,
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

/// Keeps an active [`SnippetSession`]'s tracked tabstop byte offsets aligned after the
/// editor buffer changes from `prev_text` to `new_text`, supporting both lockstep
/// multi-cursor mirrored tabstops (`$1 ... $1`) and single-cursor edits.
fn sync_snippet_session_after_edit(session: &mut SnippetSession, prev_text: &str, new_text: &str) {
    if !session.is_active() || prev_text == new_text {
        return;
    }
    if session.has_mirrored_active_tabstop() {
        let ranges = session.active_ranges();
        let mirror_count = ranges.len();
        if mirror_count >= 2 {
            let old_span_len = ranges[0].1.saturating_sub(ranges[0].0);
            let same_len = ranges
                .iter()
                .all(|&(s, e)| e.saturating_sub(s) == old_span_len);
            let total_delta = new_text.len() as isize - prev_text.len() as isize;
            if same_len && total_delta % (mirror_count as isize) == 0 {
                let per_delta = total_delta / (mirror_count as isize);
                let candidate_len = old_span_len as isize + per_delta;
                if candidate_len >= 0 {
                    let new_active_len = candidate_len as usize;
                    let first_start = ranges[0].0;
                    let last_start = ranges[mirror_count - 1].0 as isize
                        + per_delta * ((mirror_count - 1) as isize);
                    if last_start >= 0 {
                        let ls = last_start as usize;
                        let first_end = first_start.saturating_add(new_active_len);
                        let last_end = ls.saturating_add(new_active_len);
                        if first_end <= new_text.len()
                            && last_end <= new_text.len()
                            && new_text.is_char_boundary(first_start)
                            && new_text.is_char_boundary(first_end)
                            && new_text.is_char_boundary(ls)
                            && new_text.is_char_boundary(last_end)
                            && new_text[first_start..first_end] == new_text[ls..last_end]
                        {
                            session.notify_multi_cursor_edit(new_active_len);
                            return;
                        }
                    }
                }
            }
        }
    }

    let prev_bytes = prev_text.as_bytes();
    let new_bytes = new_text.as_bytes();
    let mut prefix = 0usize;
    let max_prefix = prev_bytes.len().min(new_bytes.len());
    while prefix < max_prefix && prev_bytes[prefix] == new_bytes[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    let max_suffix = (prev_bytes.len() - prefix).min(new_bytes.len() - prefix);
    while suffix < max_suffix
        && prev_bytes[prev_bytes.len() - 1 - suffix] == new_bytes[new_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_end = prev_bytes.len() - suffix;
    let new_len = new_bytes.len() - prefix - suffix;
    session.notify_single_edit(prefix, old_end, new_len);
}

/// Returns `true` when `cursor_byte` is inside an explicit Typst command (`#xxx`), reference
/// (`@ref`), label (`<lbl>`), field access (`.`), Typst code expression (`#set ...`, `#{ ... }`),
/// or math block (`$...$`), as opposed to normal prose text in Markup mode.
fn is_typst_command_position(source: &str, cursor_byte: usize, trigger: Option<&str>) -> bool {
    if matches!(trigger, Some("#" | "@" | "<" | ".")) {
        return true;
    }
    let cursor_ctx = detect_typst_context(source, cursor_byte);
    if matches!(
        cursor_ctx,
        TypstCursorContext::Code | TypstCursorContext::MathInline | TypstCursorContext::MathDisplay
    ) {
        return true;
    }
    let bytes = source.as_bytes();
    let mut start = cursor_byte.min(bytes.len());
    while start > 0 {
        let b = bytes[start - 1];
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' {
            start -= 1;
        } else {
            break;
        }
    }
    start > 0 && matches!(bytes[start - 1], b'#' | b'@' | b'<')
}

/// Returns `true` when hovering `byte_offset` in a Typst buffer targets a Typst command (`#xxx`),
/// package import (`"@preview/..."` / `"@local/..."`), reference (`@ref`), label (`<lbl>`), or
/// identifier inside Typst code/math mode (never normal prose words in Markup mode).
fn is_typst_hover_command_target(source: &str, byte_offset: usize) -> bool {
    if inspect_package_spec_at_cursor(source, byte_offset).is_some() {
        return true;
    }
    let (start, end) = typst_word_bounds_around_byte(source, byte_offset);
    if start == end {
        return false;
    }
    let bytes = source.as_bytes();
    if start > 0 && matches!(bytes[start - 1], b'#' | b'@' | b'<') {
        return true;
    }
    matches!(
        detect_typst_context(source, byte_offset),
        TypstCursorContext::Code | TypstCursorContext::MathInline | TypstCursorContext::MathDisplay
    )
}

fn build_typst_editor_completions(
    query: &str,
    trigger: Option<&str>,
    source: &str,
    cursor_byte: usize,
    user_snippets: &[OwnedTypstSnippet],
) -> Vec<EditorCompletionItem> {
    // When typing normal prose in Typst Markup (no `#xxx`, `@ref`, `<lbl>`, code, or `$math$`),
    // offer lightweight plain-text buffer word autocomplete only, never Typst command documentation!
    if !is_typst_command_position(source, cursor_byte, trigger) {
        if query.chars().count() < 2 {
            return Vec::new();
        }
        return extract_buffer_word_completions(source, query, 16)
            .into_iter()
            .map(|w| {
                let mut ci = EditorCompletionItem::new(w);
                ci.kind = Some(EditorCompletionKind::Text);
                ci
            })
            .collect();
    }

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

    // 2. Context-aware TypstSnippets & workspace `.code-snippets` via NSH native
    //    `EditorCompletionKind::Snippet` expansion with Tab/Shift+Tab placeholder walking.
    let trimmed = query.trim_start_matches('#');
    let cursor_ctx = detect_typst_context(source, cursor_byte);
    let mut matched_snippets = match_typst_snippets(trimmed, cursor_ctx, user_snippets, 12);
    if cursor_ctx == TypstCursorContext::Code && matched_snippets.len() < 12 {
        matched_snippets.extend(match_typst_snippets(
            trimmed,
            TypstCursorContext::Markup,
            user_snippets,
            12 - matched_snippets.len(),
        ));
    }
    for snippet in matched_snippets {
        let Some(primary_trigger) = snippet.triggers.first() else {
            continue;
        };
        let label = primary_trigger.clone();
        if seen.insert(label.clone()) {
            let mut item = EditorCompletionItem::new(label);
            item.kind = Some(EditorCompletionKind::Snippet);
            item.detail = Some(SharedString::from(format!(
                "{} | {}",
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
                    "Symbol {}: {}\nCategory: {}\nTypst identifier: `{}`",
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

fn typst_word_bounds_around_byte(text: &str, byte_offset: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let mut clamped = byte_offset.min(bytes.len());
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.';
    if clamped < bytes.len()
        && matches!(bytes[clamped], b'#' | b'@' | b'<')
        && clamped + 1 < bytes.len()
        && is_ident(bytes[clamped + 1])
    {
        clamped += 1;
    }
    let mut start = clamped;
    while start > 0 && is_ident(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = clamped;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    (start, end)
}

fn extract_word_around_byte(text: &str, byte_offset: usize) -> String {
    let (start, end) = typst_word_bounds_around_byte(text, byte_offset);
    text.get(start..end).unwrap_or("").to_owned()
}

#[cfg(test)]
struct EditorDecorationContext<'a> {
    source: &'a str,
    active_lang: &'a str,
    conceal_enabled: bool,
    conceal_mode_str: &'a str,
    caret_lines: &'a [u32],
    review_comments: &'a [ReviewComment],
    inlay_hints: &'a [LspInlayHint],
    semantic_tokens: &'a [LspSemanticToken],
    git_hunks: &'a [GutterHunk],
    flash_matches: &'a [ecclesia_modal::FlashMatch],
    focus_dim_enabled: bool,
    big_file: bool,
    cursor_line0: u32,
    editor_font_pt: f32,
    ui_font_scale: f32,
    is_dark: bool,
}

/// Theme-harmonized WCAG-AAA color for concealed inline Typst math symbols, big operators, and
/// scripts (since NSH's `label_box` renders concealed text through `label_style` rather than
/// `EditorToken`).
fn math_conceal_color(style: MathSpanStyle, category: MathSymCategory, is_dark: bool) -> Hsla {
    match style {
        MathSpanStyle::BigOperator => {
            if is_dark {
                hsla(0.56, 0.90, 0.74, 1.0) // Luminous sky blue for tall ∫ / ∑ / ∏
            } else {
                hsla(0.58, 0.86, 0.34, 1.0) // Deep sapphire for tall ∫ / ∑ / ∏
            }
        }
        MathSpanStyle::Differential => {
            if is_dark {
                hsla(0.59, 0.24, 0.80, 1.0) // Crisp upright differential d
            } else {
                hsla(0.60, 0.22, 0.28, 1.0)
            }
        }
        MathSpanStyle::Superscript | MathSpanStyle::Subscript => {
            if is_dark {
                hsla(0.11, 0.76, 0.78, 1.0) // Warm amber-ivory harmonizing with math identifiers
            } else {
                hsla(0.62, 0.52, 0.26, 1.0) // Crisp deep slate-indigo
            }
        }
        MathSpanStyle::SpacePill => {
            if is_dark {
                hsla(0.58, 0.20, 0.56, 0.75)
            } else {
                hsla(0.60, 0.16, 0.48, 0.75)
            }
        }
        MathSpanStyle::Hidden => hsla(0.0, 0.0, 0.5, 0.0),
        MathSpanStyle::Normal => match category {
            MathSymCategory::Set => {
                if is_dark {
                    hsla(0.45, 0.72, 0.70, 1.0)
                } else {
                    hsla(0.45, 0.78, 0.28, 1.0)
                }
            }
            MathSymCategory::Operator | MathSymCategory::Comparison => {
                if is_dark {
                    hsla(0.56, 0.82, 0.76, 1.0)
                } else {
                    hsla(0.58, 0.80, 0.34, 1.0)
                }
            }
            MathSymCategory::Number => {
                if is_dark {
                    hsla(0.10, 0.82, 0.74, 1.0)
                } else {
                    hsla(0.06, 0.78, 0.36, 1.0)
                }
            }
            _ => {
                if is_dark {
                    hsla(0.58, 0.25, 0.90, 1.0)
                } else {
                    hsla(0.61, 0.30, 0.16, 1.0)
                }
            }
        },
    }
}

/// Converts a single [`MathConcealSpan`] into a typographically positioned NSH [`EditorDecoration`]
/// with true GPU script scaling, vertical elevation (including Level-2 nested scripts like
/// `e^(-x^2)` and `exp^(x^2)`), tall big operators, and paired vertical limit stacking
/// (`integral_0^infinity`, `sum_(i=1)^n`, `x_i^2`).
fn build_math_conceal_decoration(
    span: MathConcealSpan,
    editor_font_pt: f32,
    ui_font_scale: f32,
    is_dark: bool,
) -> EditorDecoration {
    let base_pt = if editor_font_pt.is_finite() && editor_font_pt > 4.0 {
        editor_font_pt
    } else {
        14.0
    };
    let font_scale = if ui_font_scale.is_finite() && ui_font_scale > 0.25 {
        ui_font_scale
    } else {
        1.0
    };
    let compensated_pt = |mult: f32| px((base_pt * mult / font_scale).max(4.0));

    let mut dec = EditorDecoration::default();
    dec.range = EditorRange::new(
        EditorPosition::new(span.line, span.start_col_utf16),
        EditorPosition::new(span.line, span.end_col_utf16),
    );
    dec.label = Some(SharedString::from(span.replacement));
    dec.font_family = Some(SharedString::from(DEFAULT_MATH_FONT_STACK));
    dec.token = Some(match span.style {
        MathSpanStyle::Normal | MathSpanStyle::BigOperator | MathSpanStyle::Differential => {
            EditorToken::Keyword
        }
        MathSpanStyle::Superscript | MathSpanStyle::Subscript => EditorToken::Number,
        MathSpanStyle::SpacePill => EditorToken::Attr,
        MathSpanStyle::Hidden => EditorToken::Comment,
    });

    if span.style == MathSpanStyle::Hidden {
        dec.label_style = Some(Style::from(StyleRefinement::default().w(px(0.0))));
        return dec;
    }

    let color = math_conceal_color(span.style, span.category, is_dark);
    let mut style_ref = StyleRefinement::default().text_color(color);

    match span.style {
        MathSpanStyle::BigOperator => {
            // Tall stately n-ary operator (`∫`, `∑`, `∏`): NSH expands only this row's line height
            // in proportion so upper and lower limits have generous collision-free headroom, and
            // `font_weight` lets the editor measure the medium-weight operator advance accurately.
            dec.font_size = Some(compensated_pt(1.48));
            dec.font_weight = Some(FontWeight::MEDIUM);
            style_ref = style_ref.translate_y(px(base_pt * 0.03));
        }
        MathSpanStyle::Differential => {
            // Upright `d` tucked slightly closer to the following variable (`dif x` -> `dx`).
            style_ref = style_ref.mr(px(-base_pt * 0.16));
        }
        MathSpanStyle::Superscript | MathSpanStyle::Subscript => {
            let layout = span.script;
            let (size_mult, dy_em) = match (layout.level, layout.base) {
                (MathScriptLevel::Sup1, MathLimitBase::SlantedIntegral) => (0.66, -0.52),
                (MathScriptLevel::Sub1, MathLimitBase::SlantedIntegral) => (0.66, 0.50),
                (MathScriptLevel::Sup1, MathLimitBase::UprightBigOp) => (0.66, -0.52),
                (MathScriptLevel::Sub1, MathLimitBase::UprightBigOp) => (0.66, 0.48),
                (MathScriptLevel::Sup1, MathLimitBase::Normal) => (0.70, -0.34),
                (MathScriptLevel::Sub1, MathLimitBase::Normal) => (0.70, 0.34),
                (MathScriptLevel::SupSup, _) => (0.54, -0.60),
                (MathScriptLevel::SupSub, _) => (0.54, -0.14),
                (MathScriptLevel::SubSup, _) => (0.54, 0.14),
                (MathScriptLevel::SubSub, _) => (0.54, 0.58),
                (MathScriptLevel::Baseline, _) => {
                    if span.style == MathSpanStyle::Superscript {
                        (0.70, -0.34)
                    } else {
                        (0.70, 0.34)
                    }
                }
            };
            dec.font_size = Some(compensated_pt(size_mult));
            style_ref = style_ref.translate_y(px(base_pt * dy_em));

            // Optical kerning & paired vertical limit stacking (`integral_0^infinity`,
            // `sum_(i=1)^n`, `x_i^2`).
            if layout.paired_stack_start || layout.paired_stack_end {
                let peer_w = (f32::from(layout.peer_width_milli_em) / 1000.0) * base_pt;
                let own_w = (f32::from(layout.own_width_milli_em) / 1000.0) * base_pt;
                let x_start = match layout.base {
                    MathLimitBase::SlantedIntegral => {
                        if layout.level.is_superscript() {
                            base_pt * 0.14
                        } else {
                            -base_pt * 0.14
                        }
                    }
                    MathLimitBase::UprightBigOp => {
                        if peer_w > own_w {
                            (peer_w - own_w) * 0.5
                        } else {
                            0.0
                        }
                    }
                    MathLimitBase::Normal => 0.0,
                };
                if layout.paired_stack_start {
                    style_ref = style_ref.ml(px(x_start - peer_w));
                }
                if layout.paired_stack_end {
                    let overhang = (x_start + own_w) - peer_w;
                    let min_advance = 1.5_f32;
                    if overhang < min_advance {
                        style_ref = style_ref.mr(px(min_advance - overhang));
                    }
                }
            } else if layout.base == MathLimitBase::SlantedIntegral {
                // First (or sole) limit on a slanted integral: tuck lower limit snugly into the
                // lower-left curve of `∫`, keep upper limit cleanly beside the upper-right hook.
                if layout.level == MathScriptLevel::Sub1 {
                    style_ref = style_ref.ml(px(-base_pt * 0.14));
                } else if layout.level == MathScriptLevel::Sup1 {
                    style_ref = style_ref.ml(px(base_pt * 0.02));
                }
            }
        }
        MathSpanStyle::Normal | MathSpanStyle::SpacePill | MathSpanStyle::Hidden => {}
    }

    dec.label_style = Some(Style::from(style_ref));
    dec
}

/// Builds document-scoped static decorations (LSP semantic tokens, unresolved review comments,
/// Git gutter hunks, and inline `TODO`/`FIXME` tags) that depend only on document/metadata edits
/// and never need recomputation on cursor moves or editor font zoom.
fn build_static_document_decorations(
    source: &str,
    active_lang: &str,
    big_file: bool,
    review_comments: &[ReviewComment],
    semantic_tokens: &[LspSemanticToken],
    git_hunks: &[GutterHunk],
) -> Vec<EditorDecoration> {
    let mut out = Vec::new();

    if !big_file && active_lang == "typst" && source.len() <= 250_000 {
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
    }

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

    for hunk in git_hunks.iter().take(400) {
        let mut dec = EditorDecoration::default();
        let mut gutter = EditorGutterMark::default();
        match hunk.kind {
            HunkKind::Added => {
                let end_line = hunk.after_end.saturating_sub(1).max(hunk.after_start);
                dec.range = EditorRange::new(
                    EditorPosition::new(hunk.after_start, 0),
                    EditorPosition::new(end_line, 0),
                );
                gutter.placement = EditorGutterPlacement::Lines;
                gutter.class = Some(SharedString::from("bg-emerald-500"));
            }
            HunkKind::Modified => {
                let end_line = hunk.after_end.saturating_sub(1).max(hunk.after_start);
                dec.range = EditorRange::new(
                    EditorPosition::new(hunk.after_start, 0),
                    EditorPosition::new(end_line, 0),
                );
                gutter.placement = EditorGutterPlacement::Lines;
                gutter.class = Some(SharedString::from("bg-sky-500"));
            }
            HunkKind::Deleted => {
                dec.range = EditorRange::new(
                    EditorPosition::new(hunk.after_start, 0),
                    EditorPosition::new(hunk.after_start, 0),
                );
                gutter.placement = EditorGutterPlacement::Before;
                gutter.class = Some(SharedString::from("bg-rose-500"));
            }
        }
        dec.gutter = Some(gutter);
        out.push(dec);
    }

    if !big_file {
        for todo in scan_buffer_todos(source).into_iter().take(200) {
            let tag_len = u32::try_from(todo.tag_byte_end.saturating_sub(todo.byte_start))
                .unwrap_or(4)
                .max(1);
            let mut dec = EditorDecoration::default();
            dec.range = EditorRange::new(
                EditorPosition::new(todo.line, todo.col),
                EditorPosition::new(todo.line, todo.col.saturating_add(tag_len)),
            );
            let cls = match todo.kind {
                TodoKind::Fixme => "bg-rose-500/25 text-rose-400 font-bold rounded-sm",
                TodoKind::Warn => "bg-amber-500/25 text-amber-400 font-bold rounded-sm",
                TodoKind::Hack => "bg-orange-500/25 text-orange-400 font-bold rounded-sm",
                TodoKind::Todo => "bg-sky-500/25 text-sky-400 font-bold rounded-sm",
                TodoKind::Perf => "bg-purple-500/25 text-purple-400 font-bold rounded-sm",
                TodoKind::Note => "bg-emerald-500/25 text-emerald-400 font-bold rounded-sm",
            };
            dec.class = Some(SharedString::from(cls));
            out.push(dec);
        }
    }

    out
}

/// Builds line-scoped decorations (filtered math conceals from precomputed spans, LSP inlay hints,
/// active indentation scope highlight, and optional Focus Mode paragraph dimming) that change only
/// when the active caret line or settled decoration font changes, never on horizontal same-line
/// movement or active zoom gestures.
#[allow(clippy::too_many_arguments)]
fn build_line_scoped_decorations(
    source: &str,
    active_lang: &str,
    big_file: bool,
    all_math_spans: &[MathConcealSpan],
    caret_lines: &[u32],
    inlay_hints: &[LspInlayHint],
    focus_dim_enabled: bool,
    cursor_line0: u32,
    editor_font_pt: f32,
    ui_font_scale: f32,
    is_dark: bool,
) -> Vec<EditorDecoration> {
    let mut out = Vec::new();

    if !big_file && active_lang == "typst" && source.len() <= 250_000 {
        if !all_math_spans.is_empty() {
            let caret_ranges: Vec<(u32, u32)> = caret_lines.iter().map(|&l| (l, l)).collect();
            let visible_spans = filter_conceals_for_active_lines(all_math_spans, &caret_ranges, 0);
            for span in visible_spans.into_iter().take(600) {
                out.push(build_math_conceal_decoration(
                    span,
                    editor_font_pt,
                    ui_font_scale,
                    is_dark,
                ));
            }
        }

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

    if !big_file {
        if let Some(scope) = compute_active_indent_scope(source, cursor_line0)
            && scope.end_line > scope.start_line
            && scope.end_line.saturating_sub(scope.start_line) <= 200
        {
            let mut dec = EditorDecoration::default();
            dec.range = EditorRange::new(
                EditorPosition::new(scope.start_line, 0),
                EditorPosition::new(scope.end_line, 0),
            );
            dec.line_class = Some(SharedString::from("bg-current/5"));
            out.push(dec);
        }

        if focus_dim_enabled {
            let (p_start, p_end) = compute_focus_paragraph_range(source, cursor_line0);
            let lines_vec: Vec<&str> = source.lines().collect();
            let total_lines = u32::try_from(lines_vec.len()).unwrap_or(0);
            let win_start = cursor_line0.saturating_sub(100);
            let win_end = cursor_line0.saturating_add(100).min(total_lines);
            for line_idx in win_start..win_end {
                if line_idx >= p_start && line_idx <= p_end {
                    continue;
                }
                let Some(line_str) = lines_vec.get(line_idx as usize) else {
                    continue;
                };
                let line_u16 = u32::try_from(line_str.encode_utf16().count()).unwrap_or(0);
                if line_u16 == 0 {
                    continue;
                }
                let mut dec = EditorDecoration::default();
                dec.range = EditorRange::new(
                    EditorPosition::new(line_idx, 0),
                    EditorPosition::new(line_idx, line_u16),
                );
                dec.class = Some(SharedString::from("opacity-35"));
                out.push(dec);
            }
        }
    }

    out
}

/// Builds inline Flash jump label decorations for active jump targets.
fn build_flash_jump_decorations(
    flash_matches: &[ecclesia_modal::FlashMatch],
) -> Vec<EditorDecoration> {
    flash_matches
        .iter()
        .take(64)
        .map(|m| {
            let mut dec = EditorDecoration::default();
            dec.range = EditorRange::new(
                EditorPosition::new(m.line, m.col_utf16),
                EditorPosition::new(m.line, m.col_utf16.saturating_add(1)),
            );
            dec.label = Some(SharedString::from(m.label.to_ascii_uppercase().to_string()));
            dec.label_class = Some(SharedString::from(
                "bg-amber-400 text-black font-bold rounded px-1",
            ));
            dec
        })
        .collect()
}

#[cfg(test)]
fn build_editor_decorations(ctx: &EditorDecorationContext<'_>) -> Vec<EditorDecoration> {
    let mut out = build_static_document_decorations(
        ctx.source,
        ctx.active_lang,
        ctx.big_file,
        ctx.review_comments,
        ctx.semantic_tokens,
        ctx.git_hunks,
    );

    let all_math_spans = if !ctx.big_file
        && ctx.active_lang == "typst"
        && ctx.source.len() <= 250_000
        && ctx.conceal_enabled
    {
        let mode = match ctx.conceal_mode_str.trim().to_ascii_lowercase().as_str() {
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
        compute_math_conceals(ctx.source, &cfg)
    } else {
        Vec::new()
    };

    out.extend(build_line_scoped_decorations(
        ctx.source,
        ctx.active_lang,
        ctx.big_file,
        &all_math_spans,
        ctx.caret_lines,
        ctx.inlay_hints,
        ctx.focus_dim_enabled,
        ctx.cursor_line0,
        ctx.editor_font_pt,
        ctx.ui_font_scale,
        ctx.is_dark,
    ));
    out.extend(build_flash_jump_decorations(ctx.flash_matches));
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
                " | {reply_count} repl{}",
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
            .border_b_1()
            .border_color(move || theme().border)
            .child(
                view()
                    .w(px(2.0))
                    .h_full()
                    .rounded_full()
                    .flex_shrink(0.0)
                    .bg(move || theme().primary),
            )
            .child(pill_badge(format!("Comment | {author}{reply_badge}")))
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

/// Clamps a floating editor popover's `(x, y)` anchor cleanly inside the visible viewport while
/// avoiding the left activity rail/sidebar (`min_left`), top chrome (`48px`), right margin
/// (`12px`), and bottom status bar (`36px`).
#[must_use]
fn clamp_popover_anchor(
    x: f32,
    y: f32,
    popover_w: f32,
    popover_h: f32,
    min_left: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let vw = if viewport_w.is_finite() && viewport_w > 0.0 {
        viewport_w
    } else {
        1280.0
    };
    let vh = if viewport_h.is_finite() && viewport_h > 0.0 {
        viewport_h
    } else {
        800.0
    };
    let max_x = (vw - popover_w - 12.0).max(16.0);
    let safe_min_x = min_left.clamp(16.0, max_x);
    let min_y = 48.0_f32;
    let max_y = (vh - popover_h - 36.0).max(min_y);
    let ax = if x.is_finite() { x } else { safe_min_x };
    let ay = if y.is_finite() { y } else { min_y };
    (ax.clamp(safe_min_x, max_x), ay.clamp(min_y, max_y))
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
        let markup_items = build_typst_editor_completions("eq", Some("#"), "#eq", 3, &[]);
        let eq = markup_items
            .iter()
            .find(|item| item.kind == Some(EditorCompletionKind::Snippet))
            .expect("expected at least one native NSH 0.8.0 snippet completion for `#eq`");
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
        let decs = build_editor_decorations(&EditorDecorationContext {
            source: src,
            active_lang: "typst",
            conceal_enabled: false,
            conceal_mode_str: "off",
            caret_lines: &[1],
            review_comments: &[],
            inlay_hints: &hints,
            semantic_tokens: &sem,
            git_hunks: &[],
            flash_matches: &[],
            focus_dim_enabled: false,
            big_file: false,
            cursor_line0: 1,
            editor_font_pt: 14.0,
            ui_font_scale: 1.0,
            is_dark: true,
        });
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
            !decs
                .iter()
                .any(|d| d.class.as_deref().is_some_and(|c| c.contains("#2563eb"))),
            "color literals must not emit fragmented per-token background pill classes"
        );
        let swatch_decs = crate::color_swatches::build_color_swatch_decorations(src);
        assert!(
            swatch_decs.iter().any(|d| {
                d.range.start == EditorPosition::new(0, 8)
                    && d.range.end == EditorPosition::new(0, 9)
                    && d.label.as_deref() == Some(" ")
                    && d.label_style.is_some()
            }),
            "expected clean 12x12 inline color swatch square on preceding space before rgb(\"#2563eb\")"
        );
        assert!(
            find_color_match_at_swatch_click(src, 0, 8).is_some(),
            "clicking the inline swatch square opens the color picker"
        );
        assert!(
            find_color_match_at_swatch_click(src, 0, 16).is_none(),
            "clicking inside rgb(\"#256|3eb\") must not hijack caret placement"
        );
    }

    #[test]
    fn editor_decorations_emit_git_hunks_todos_dim_flash_and_respect_big_file_guard() {
        let src = "fn alpha() {\n    // TODO: refactor pipeline\n    let x = 1;\n}\n\nfn beta() {\n    // FIXME: edge case\n}\n";
        let hunks = vec![
            GutterHunk {
                kind: HunkKind::Added,
                before_start: 0,
                before_end: 0,
                after_start: 1,
                after_end: 3,
            },
            GutterHunk {
                kind: HunkKind::Deleted,
                before_start: 4,
                before_end: 5,
                after_start: 5,
                after_end: 5,
            },
        ];
        let flash = vec![ecclesia_modal::FlashMatch {
            label: 'a',
            line: 5,
            col_utf16: 3,
            byte_start: 0,
            byte_end: 4,
        }];
        let decs = build_editor_decorations(&EditorDecorationContext {
            source: src,
            active_lang: "rust",
            conceal_enabled: false,
            conceal_mode_str: "off",
            caret_lines: &[1],
            review_comments: &[],
            inlay_hints: &[],
            semantic_tokens: &[],
            git_hunks: &hunks,
            flash_matches: &flash,
            focus_dim_enabled: true,
            big_file: false,
            cursor_line0: 1,
            editor_font_pt: 14.0,
            ui_font_scale: 1.0,
            is_dark: true,
        });
        assert!(
            decs.iter().any(|d| {
                d.gutter
                    .as_ref()
                    .and_then(|g| g.class.as_deref())
                    .is_some_and(|c| c.contains("emerald"))
            }),
            "expected green Git Added gutter mark"
        );
        assert!(
            decs.iter().any(|d| {
                d.gutter
                    .as_ref()
                    .is_some_and(|g| g.placement == EditorGutterPlacement::Before)
            }),
            "expected red Git Deleted boundary gutter mark"
        );
        assert!(
            decs.iter()
                .any(|d| d.class.as_deref().is_some_and(|c| c.contains("sky-400"))),
            "expected inline TODO highlight decoration"
        );
        assert!(
            decs.iter()
                .any(|d| d.class.as_deref() == Some("opacity-35") && d.range.start.line >= 5),
            "expected Zen focus dimming outside active paragraph"
        );
        assert!(
            decs.iter()
                .any(|d| d.label.as_deref() == Some("A") && d.range.start.line == 5),
            "expected Flash jump uppercase label decoration"
        );

        // Big-file auto-guard disables heavy TODO/scope/dim passes while preserving Git gutter & Flash.
        let big_decs = build_editor_decorations(&EditorDecorationContext {
            source: src,
            active_lang: "rust",
            conceal_enabled: false,
            conceal_mode_str: "off",
            caret_lines: &[1],
            review_comments: &[],
            inlay_hints: &[],
            semantic_tokens: &[],
            git_hunks: &hunks,
            flash_matches: &[],
            focus_dim_enabled: true,
            big_file: true,
            cursor_line0: 1,
            editor_font_pt: 14.0,
            ui_font_scale: 1.0,
            is_dark: true,
        });
        assert!(
            !big_decs
                .iter()
                .any(|d| d.class.as_deref() == Some("opacity-35")),
            "big-file guard should skip focus dimming"
        );
        assert!(
            !big_decs
                .iter()
                .any(|d| d.class.as_deref().is_some_and(|c| c.contains("sky-400"))),
            "big-file guard should skip TODO highlight scanning"
        );
    }

    #[test]
    fn typst_hover_and_completions_scope_docs_to_hash_commands_and_use_plain_text_for_prose() {
        let doc = "= Introduction\n\nThe table on this page describes theology and tabulation.\n#table(columns: 2)[A][B]\n#set page(paper: \"a4\")\n$alpha + beta$\n";

        // 1. Hovering normal prose words ("table", "page") must NOT trigger Typst doc hover.
        let prose_table = doc.find("The table").expect("prose table") + 5;
        let prose_page = doc.find("this page").expect("prose page") + 6;
        assert!(
            !is_typst_hover_command_target(doc, prose_table),
            "plain prose 'table' must not trigger Typst documentation hover"
        );
        assert!(
            !is_typst_hover_command_target(doc, prose_page),
            "plain prose 'page' must not trigger Typst documentation hover"
        );

        // 2. Hovering `#table`, `#set`, code args (`paper`), or math (`alpha`) MUST trigger doc hover.
        let hash_table = doc.find("#table").expect("#table") + 2;
        let code_paper = doc.find("paper:").expect("code arg") + 2;
        let math_alpha = doc.find("alpha").expect("math symbol") + 2;
        assert!(is_typst_hover_command_target(doc, hash_table));
        assert!(is_typst_hover_command_target(doc, code_paper));
        assert!(is_typst_hover_command_target(doc, math_alpha));

        // 3. Typing normal prose ("tab") gives normal plain-text autocomplete only (no doc hover).
        let prose_cursor = doc.find("tabulation").expect("prose cursor") + 3;
        let prose_items = build_typst_editor_completions("tab", None, doc, prose_cursor, &[]);
        assert!(
            prose_items
                .iter()
                .all(|i| i.kind == Some(EditorCompletionKind::Text) && i.documentation.is_none()),
            "normal prose typing should only offer lightweight plain-text autocomplete without docs: {prose_items:?}"
        );
        // Single-char typing in prose should stay quiet (no popup spam).
        let single_char_items = build_typst_editor_completions("t", None, doc, prose_cursor, &[]);
        assert!(single_char_items.is_empty());

        // 4. Typing `#tab` gives Typst command completions WITH documentation!
        let cmd_src = "Intro\n#tab";
        let cmd_items = build_typst_editor_completions("tab", None, cmd_src, cmd_src.len(), &[]);
        assert!(
            cmd_items
                .iter()
                .any(|i| i.label.contains("table") && i.documentation.is_some()),
            "typing #tab must surface Typst command completions with documentation: {cmd_items:?}"
        );
    }

    #[test]
    fn snippet_session_syncs_mirrored_multi_cursor_and_single_edits() {
        let expanded = expand_snippet("<${1:div}>$2</$1>$0", &SnippetContext::default());
        assert_eq!(expanded.text, "<div></div>");
        let mut session = SnippetSession::from_expanded(0, &expanded);
        assert!(session.has_mirrored_active_tabstop());
        assert_eq!(session.active_ranges(), vec![(1, 4), (7, 10)]);

        // Lockstep multi-cursor replacement: "div" -> "section" at both `$1` mirrors.
        sync_snippet_session_after_edit(&mut session, "<div></div>", "<section></section>");
        assert_eq!(session.active_ranges(), vec![(1, 8), (11, 18)]);

        // Stepping Tab lands cleanly between `<section>` and `</section>` at `$2`.
        let step2 = session.next_tabstop_ranges();
        assert_eq!(step2, vec![(9, 9)]);

        // Single-cursor typing inside `$2` shifts `$0` forward cleanly.
        sync_snippet_session_after_edit(
            &mut session,
            "<section></section>",
            "<section>Hello</section>",
        );
        let step0 = session.next_tabstop_ranges();
        assert_eq!(step0, vec![(24, 24)]);
    }

    #[test]
    fn inline_typst_math_decorations_stack_integral_limits_and_elevate_nested_exponents() {
        let src = "$ integral_0^infinity e^(-x^2) dif x = sqrt(pi) / 2 $\n$ exp^(x^2) $\n\n";
        let decs = build_editor_decorations(&EditorDecorationContext {
            source: src,
            active_lang: "typst",
            conceal_enabled: true,
            conceal_mode_str: "complex",
            caret_lines: &[2],
            review_comments: &[],
            inlay_hints: &[],
            semantic_tokens: &[],
            git_hunks: &[],
            flash_matches: &[],
            focus_dim_enabled: false,
            big_file: false,
            cursor_line0: 2,
            editor_font_pt: 14.0,
            ui_font_scale: 1.0,
            is_dark: true,
        });

        // 1. Integral symbol is enlarged (> 14pt) with explicit style.
        let int_dec = decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("∫"))
            .expect("expected enlarged integral decoration");
        assert!(
            int_dec.font_size.is_some_and(|fs| fs.0 > 18.0),
            "expected BigOperator integral font_size > 18pt, got {:?}",
            int_dec.font_size
        );
        assert!(int_dec.label_style.is_some());

        // 2. Integral lower `0` and upper `∞` limits are styled small scripts (never flat baseline!).
        let lim_zero = decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("0"))
            .expect("expected integral lower limit '0'");
        let lim_inf = decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("∞"))
            .expect("expected integral upper limit '∞'");
        assert!(
            lim_zero
                .font_size
                .is_some_and(|fs| (8.0..=11.0).contains(&fs.0)),
            "expected small lower limit font_size, got {:?}",
            lim_zero.font_size
        );
        assert!(
            lim_inf
                .font_size
                .is_some_and(|fs| (8.0..=11.0).contains(&fs.0)),
            "expected small upper limit font_size, got {:?}",
            lim_inf.font_size
        );
        assert!(lim_zero.label_style.is_some());
        assert!(lim_inf.label_style.is_some());

        // 3. Nested Gaussian exponent `e^(-x^2)` emits Level-1 `−x` and strictly smaller Level-2 `2`.
        let sup1_neg_x = decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("−x"))
            .expect("expected Level-1 superscript '−x'");
        let sup2_sq = decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("2"))
            .expect("expected Level-2 nested superscript '2'");
        let fs1 = sup1_neg_x.font_size.expect("Sup1 font_size").0;
        let fs2 = sup2_sq.font_size.expect("SupSup font_size").0;
        assert!(
            fs2 < fs1 && fs1 < 14.0,
            "nested exponent hierarchy must strictly step down: fs2={fs2}, fs1={fs1}"
        );
        assert!(sup1_neg_x.label_style.is_some());
        assert!(sup2_sq.label_style.is_some());

        // 4. `exp^(x^2)` on line 1 also preserves two-level exponent hierarchy (`x` > `2`).
        let exp_x = decs
            .iter()
            .find(|d| d.range.start.line == 1 && d.label.as_deref() == Some("x"))
            .expect("expected exp^(x^2) Level-1 'x'");
        let exp_2 = decs
            .iter()
            .find(|d| d.range.start.line == 1 && d.label.as_deref() == Some("2"))
            .expect("expected exp^(x^2) Level-2 '2'");
        assert!(
            exp_2.font_size.map_or(99.0, |p| p.0) < exp_x.font_size.map_or(0.0, |p| p.0),
            "expected nested exponent 2 smaller than x in exp^(x^2)"
        );

        // 5. Differential `dif` renders tight `d` with custom spacing style.
        let dif_dec = decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("d"))
            .expect("expected differential 'd'");
        assert!(dif_dec.label_style.is_some());

        // 6. UI font_scale compensation prevents NSH from double-scaling math font sizes.
        let scaled_decs = build_editor_decorations(&EditorDecorationContext {
            source: src,
            active_lang: "typst",
            conceal_enabled: true,
            conceal_mode_str: "complex",
            caret_lines: &[2],
            review_comments: &[],
            inlay_hints: &[],
            semantic_tokens: &[],
            git_hunks: &[],
            flash_matches: &[],
            focus_dim_enabled: false,
            big_file: false,
            cursor_line0: 2,
            editor_font_pt: 14.0,
            ui_font_scale: 1.25,
            is_dark: false,
        });
        let scaled_int = scaled_decs
            .iter()
            .find(|d| d.range.start.line == 0 && d.label.as_deref() == Some("∫"))
            .expect("scaled integral");
        assert_eq!(
            int_dec.font_weight,
            Some(FontWeight::MEDIUM),
            "big math operators should carry explicit FontWeight::MEDIUM measurement"
        );
        assert!(
            (scaled_int.font_size.map_or(0.0, |p| p.0) * 1.25
                - int_dec.font_size.map_or(0.0, |p| p.0))
            .abs()
                < 0.05,
            "ui_font_scale must be compensated so NSH font_scale() doesn't double-scale"
        );
    }

    #[test]
    fn pasted_image_extension_detects_mime_and_filename_fallbacks() {
        assert_eq!(pasted_image_extension("image/png", "clip"), Some("png"));
        assert_eq!(pasted_image_extension("image/jpeg", "clip"), Some("jpg"));
        assert_eq!(pasted_image_extension("image/webp", "clip"), Some("webp"));
        assert_eq!(
            pasted_image_extension("image/svg+xml", "diagram.svg"),
            Some("svg")
        );
        assert_eq!(
            pasted_image_extension("application/octet-stream", "diagram.PNG"),
            Some("png")
        );
        assert_eq!(pasted_image_extension("text/plain", "notes.txt"), None);
    }
}
