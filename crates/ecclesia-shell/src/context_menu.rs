#![forbid(unsafe_code)]
//! Notepad++-inspired cascading editor right-click context menu (`on_context_menu` & `Shift+F10`)
//! with a crisp left icon gutter, compact zero-scroll top-level structure, hover-triggered side
//! flyout submenus (`>`), and combined **Notepad++**, **VS Code**, and **Zed** power actions:
//!
//! - **Core Clipboard & Selection:** Cut, Copy, Paste, Delete, Select All, Begin/End Select.
//! - **Style Token Highlighting (Cascading Submenus):** `Style all occurrences of token >`,
//!   `Style one token >`, and `Clear style >` across 5 independent color slots.
//! - **Cascading Tool Submenus:** `Plugin commands >` (Base64 Encode/Decode, Copy Text with Syntax
//!   Highlighting, Copy Trimmed, URL/HTML/JSON/SHA-256, Insert Date & Time, Color Picker),
//!   `Text & Line Tools >` (developer case transforms & line ops), `Selection & Code >` (VS Code +
//!   Zed selection, multi-cursor, Surround, LSP Go to Definition / References / Rename / Format /
//!   Diff / Local History), plus contextual `Typst Format & Tools >` / `Markdown Format & Tools >`.
//! - **Direct Case & Prose Tools:** `UPPERCASE`, `lowercase`, `Title Case`, `Sentence case`, and
//!   `Count Selected Words` (with live inline word/char count pill).
//! - **File, Web, Comments, Folding & Code Map:** `Open File`, `Search on Internet`,
//!   `Toggle Single Line Comment`, `Block Comment`, `Block Uncomment`, `Hide Lines`, and
//!   `Show / Hide Code Map`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ecclesia_search::{Base64Variant, SpellIssue, WordSpanAtCursor, base64_encode};
use ecclesia_ui::controls::{keycap, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view_tinted};
use nsh_base::{EditorCommand, button, theme};
use nsh_core::element::{BorderCurve, MouseEvent};
use nsh_core::prelude::*;

use crate::commands::CommandId;

/// Main context menu width in logical points (compact Windows 11 / Notepad++ proportion).
const MAIN_MENU_WIDTH_PX: f32 = 270.0;
/// Cascading side flyout submenu width in logical points.
const SUBMENU_WIDTH_PX: f32 = 258.0;
/// Subtle overlap gap between main menu edge and cascading flyout card.
const SUBMENU_GAP_PX: f32 = 2.0;

/// Reactive state for the floating editor right-click context menu.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct EditorContextMenuState {
    /// Whether the menu is currently visible.
    pub open: bool,
    /// Anchor X coordinate in root window points.
    pub x: f32,
    /// Anchor Y coordinate in root window points.
    pub y: f32,
    /// Current window width in logical points (used to flip cascading flyouts left near edge).
    pub viewport_w: f32,
    /// Current window height in logical points (used to clamp menu & flyouts cleanly on screen).
    pub viewport_h: f32,
    /// Misspelled word span under the right-click pointer (if any).
    pub misspelled_word: Option<WordSpanAtCursor>,
    /// Ranked spelling replacement suggestions for [`Self::misspelled_word`].
    pub suggestions: Vec<String>,
    /// Whether the editor currently has a non-empty text selection.
    pub has_selection: bool,
    /// Exact text currently selected (or empty when caret only).
    pub selected_text: String,
    /// Word count inside the current selection (0 when no selection).
    pub selection_words: usize,
    /// Character count inside the current selection (0 when no selection).
    pub selection_chars: usize,
    /// Active Begin/End Select anchor `(1-based line, 1-based col)` when awaiting End Select.
    pub begin_select_anchor: Option<(u32, u32)>,
    /// Whether the active editor buffer is a Typst (`.typ`) document, enabling the
    /// `Typst Format & Tools >` cascading submenu.
    pub is_typst: bool,
    /// Whether the active editor buffer is a Markdown (`.md`) document, enabling the
    /// `Markdown Format & Tools >` cascading submenu.
    pub is_markdown: bool,
    /// Whether the right-edge Code Map (GPU Minimap & Overview Ruler) is currently visible.
    pub codemap_visible: bool,
}

/// Action emitted when the user clicks an item in the editor right-click context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContextMenuAction {
    /// Replace a misspelled word in-place using its exact UTF-16 span.
    ReplaceWord {
        /// Exact word span in the active buffer.
        span: WordSpanAtCursor,
        /// Chosen dictionary suggestion.
        replacement: String,
    },
    /// Add the misspelled word to `.ecclesia/dictionary.txt`.
    AddToDictionary(String),
    /// Ignore the misspelled word for this session.
    IgnoreWord(String),
    /// Run a native `nsh_base::EditorCommand` (Cut, Copy, Paste, Delete, Select, Multi-Cursor,
    /// Expand/Shrink, Duplicate/Move Lines, Indent/Outdent, Comment, Fold/Unfold).
    EditorCmd(EditorCommand),
    /// Dispatch a shell [`CommandId`] (selection-aware Case/Line/Encode transforms, LSP, View).
    ShellCmd(CommandId),
    /// Notepad++ Begin/End Select: drops an anchor on 1st click and selects the range on 2nd click.
    BeginEndSelect,
    /// Zed-style Copy Trimmed: dedent/trim the active selection and write to the system clipboard.
    CopyTrimmedSelection,
    /// Notepad++ Plugin command: copy selection/buffer rendered as syntax-highlighted HTML via
    /// `pygments-rs`.
    CopyWithSyntaxHighlighting,
    /// Count words, characters, lines, and sentences for the active selection (or whole document)
    /// and open the live Word & Selection Count breakdown.
    CountSelectedWords,
    /// Notepad++ Open File: resolve a selected path (or path at cursor) relative to the workspace
    /// and open it in a tab (falling back to the Open File dialog).
    OpenSelectedFile,
    /// Notepad++ Block Uncomment: strips enclosing block-comment delimiters (`/* ... */`,
    /// `<!-- ... -->`, `{- ... -}`, `(* ... *)`) from the selection or active line.
    BlockUncomment,
    /// Zed / Notepad++: populate the buffer Find panel with the selected text and focus Search.
    FindSelectionInFile,
    /// Zed / VS Code: open Workspace Grep Fuzzy Picker pre-filled with the selected text.
    SearchSelectionInProject,
    /// Zed / LazyVim: surround the active selection with a delimiter pair (`(`, `"`, `` ` ``, `[`, `{`).
    SurroundWith(char),
    /// Notepad++ 5-Color Style Token: highlight EVERY occurrence of the selection/word in slot `1..=5`.
    StyleTokenSlot(u8),
    /// Notepad++ 5-Color Style One Token: highlight ONLY the single selected span/word in slot `1..=5`.
    StyleOneTokenSlot(u8),
    /// Notepad++ Clear Style: clear a single highlight slot (`1..=5`).
    ClearStyleTokenSlot(u8),
    /// Notepad++ Clear all 5 Style Token highlight slots.
    ClearAllStyleTokens,
    /// Notepad++: search the selected text on the web (blocked cleanly in Air-Gapped Offline Mode).
    SearchSelectionOnWeb,
}

/// Active cascading flyout submenu identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmenuKind {
    StyleAll,
    StyleOne,
    ClearStyle,
    PluginCommands,
    TextAndLines,
    SelectionAndCode,
    DocFormat,
}

/// Crisp 16x16 Notepad++ / Acrobat-style vector icons rendered inside the 24px left menu gutter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuIcon {
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    BeginSelect,
    Uppercase,
    Lowercase,
    TitleCase,
    SentenceCase,
    WordCount,
    HideLines,
    CodeMap,
    SpellFix,
}

impl MenuIcon {
    #[cfg(test)]
    const ALL: [Self; 14] = [
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Delete,
        Self::SelectAll,
        Self::BeginSelect,
        Self::Uppercase,
        Self::Lowercase,
        Self::TitleCase,
        Self::SentenceCase,
        Self::WordCount,
        Self::HideLines,
        Self::CodeMap,
        Self::SpellFix,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Cut => 0,
            Self::Copy => 1,
            Self::Paste => 2,
            Self::Delete => 3,
            Self::SelectAll => 4,
            Self::BeginSelect => 5,
            Self::Uppercase => 6,
            Self::Lowercase => 7,
            Self::TitleCase => 8,
            Self::SentenceCase => 9,
            Self::WordCount => 10,
            Self::HideLines => 11,
            Self::CodeMap => 12,
            Self::SpellFix => 13,
        }
    }

    const fn svg_markup(self) -> &'static str {
        match self {
            Self::Cut => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><circle cx="6.5" cy="6.5" r="3.2" fill="#C62828" fill-opacity="0.20" stroke="#C62828" stroke-width="1.9"/><circle cx="6.5" cy="17.5" r="3.2" fill="#C62828" fill-opacity="0.20" stroke="#C62828" stroke-width="1.9"/><path d="M9.2 8.7L20 18.5M9.2 15.3L20 5.5" stroke="#3D4B5E" stroke-width="2" stroke-linecap="round"/></svg>"##
            }
            Self::Copy => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><path d="M9 17H6a2 2 0 0 1-2-2V5.5a2 2 0 0 1 2-2h7a2 2 0 0 1 2 2V7H11a2 2 0 0 0-2 2v8Z" fill="#1565C0" fill-opacity="0.22"/><path d="M9 17H6a2 2 0 0 1-2-2V5.5a2 2 0 0 1 2-2h7a2 2 0 0 1 2 2V7" stroke="#1565C0" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/><rect x="9" y="7" width="11" height="13.5" rx="2" fill="#1565C0" fill-opacity="0.10" stroke="#1565C0" stroke-width="1.8"/><path d="M12 11.5h5M12 15h5" stroke="#1565C0" stroke-width="1.6" stroke-linecap="round"/></svg>"##
            }
            Self::Paste => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="5" y="4.5" width="14" height="16.5" rx="2.2" fill="#A64D00" fill-opacity="0.18" stroke="#A64D00" stroke-width="1.8"/><rect x="8.5" y="2.5" width="7" height="3.8" rx="1.2" fill="#A64D00" fill-opacity="0.28" stroke="#A64D00" stroke-width="1.7"/><path d="M8.5 11.5h7M8.5 15h5" stroke="#A64D00" stroke-width="1.7" stroke-linecap="round"/></svg>"##
            }
            Self::Delete => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><circle cx="12" cy="12" r="9" fill="#C62828" fill-opacity="0.18"/><path d="M7.5 7.5L16.5 16.5M16.5 7.5L7.5 16.5" stroke="#C62828" stroke-width="2.5" stroke-linecap="round"/></svg>"##
            }
            Self::SelectAll => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="4" y="3.5" width="16" height="17" rx="2.2" fill="#4338CA" fill-opacity="0.18" stroke="#4338CA" stroke-width="1.8"/><rect x="7" y="7" width="10" height="3" rx="1" fill="#4338CA"/><rect x="7" y="11.5" width="10" height="2.4" rx="0.9" fill="#4338CA" fill-opacity="0.72"/><rect x="7" y="15.3" width="7" height="2.2" rx="0.9" fill="#4338CA" fill-opacity="0.52"/></svg>"##
            }
            Self::BeginSelect => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="6" y="6" width="12" height="12" rx="2" fill="#0F766E" fill-opacity="0.18"/><path d="M8 4H5.5a1.5 1.5 0 0 0-1.5 1.5V8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16M16 20h2.5a1.5 1.5 0 0 0 1.5-1.5V16" stroke="#0F766E" stroke-width="1.9" stroke-linecap="round"/></svg>"##
            }
            Self::Uppercase => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="2.5" y="3.5" width="19" height="17" rx="3.5" fill="#1565C0" fill-opacity="0.16" stroke="#1565C0" stroke-width="1.6"/><path d="M5.5 16L8 8.5L10.5 16M6.3 13.6h3.4M13 16l2.6-7.5L18.2 16M13.9 13.6h3.4" stroke="#1565C0" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/></svg>"##
            }
            Self::Lowercase => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="2.5" y="3.5" width="19" height="17" rx="3.5" fill="#4338CA" fill-opacity="0.16" stroke="#4338CA" stroke-width="1.6"/><circle cx="8.2" cy="13.5" r="2.6" stroke="#4338CA" stroke-width="1.8"/><path d="M10.8 11v5.2" stroke="#4338CA" stroke-width="1.8" stroke-linecap="round"/><circle cx="15.6" cy="13.5" r="2.6" stroke="#4338CA" stroke-width="1.8"/><path d="M18.2 11v5.2" stroke="#4338CA" stroke-width="1.8" stroke-linecap="round"/></svg>"##
            }
            Self::TitleCase => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="2.5" y="3.5" width="19" height="17" rx="3.5" fill="#0F766E" fill-opacity="0.16" stroke="#0F766E" stroke-width="1.6"/><path d="M5.5 16L8.2 8.2L10.9 16M6.5 13.5h3.4" stroke="#0F766E" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/><circle cx="15.8" cy="13.6" r="2.4" stroke="#0F766E" stroke-width="1.8"/><path d="M18.2 11.2v4.8" stroke="#0F766E" stroke-width="1.8" stroke-linecap="round"/></svg>"##
            }
            Self::SentenceCase => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="2.5" y="3.5" width="19" height="17" rx="3.5" fill="#6D28D9" fill-opacity="0.16" stroke="#6D28D9" stroke-width="1.6"/><path d="M11 9.3c-.5-.8-1.5-1.1-2.5-1.1-1.3 0-2.3.7-2.3 1.8 0 2.1 5 1.3 5 4 0 1.2-1.1 2-2.6 2-1.3 0-2.3-.5-2.8-1.3" stroke="#6D28D9" stroke-width="1.85" stroke-linecap="round"/><path d="M14.2 13.5h4.2" stroke="#6D28D9" stroke-width="1.85" stroke-linecap="round"/><circle cx="18.2" cy="16" r="1.2" fill="#6D28D9"/></svg>"##
            }
            Self::WordCount => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="3" y="3.5" width="18" height="17" rx="3.5" fill="#047857" fill-opacity="0.16" stroke="#047857" stroke-width="1.7"/><path d="M9.5 7.5L8 16.5M15.8 7.5l-1.5 9M6.5 10.5h11M6 14h11" stroke="#047857" stroke-width="1.85" stroke-linecap="round"/></svg>"##
            }
            Self::HideLines => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="4" y="4" width="5.5" height="16" rx="1.4" fill="#1565C0" fill-opacity="0.22" stroke="#1565C0" stroke-width="1.7"/><path d="M13 6.5h7M13 12h7M13 17.5h7" stroke="#1565C0" stroke-width="1.8" stroke-linecap="round"/><path d="M6.7 9.5L8.7 12l-2 2.5" stroke="#1565C0" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"##
            }
            Self::CodeMap => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><rect x="3.5" y="4" width="17" height="16" rx="2.5" fill="#BE185D" fill-opacity="0.16" stroke="#BE185D" stroke-width="1.7"/><path d="M14.5 4.5v15" stroke="#BE185D" stroke-width="1.6"/><path d="M6.5 8h5M6.5 11.5h4M6.5 15h5.5M16.8 8h1.5M16.8 11h1.5M16.8 14h1.5" stroke="#BE185D" stroke-width="1.6" stroke-linecap="round"/></svg>"##
            }
            Self::SpellFix => {
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none"><circle cx="12" cy="12" r="8.5" fill="#047857" fill-opacity="0.18" stroke="#047857" stroke-width="1.8"/><path d="M8.2 12.2l2.6 2.6 5.2-5.4" stroke="#047857" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##
            }
        }
    }

    fn svg_markup_for_mode(self, dark_mode: bool, high_contrast: bool) -> String {
        const PALETTE_SWAPS: [(&str, &str); 9] = [
            ("#C62828", "#FF7B7B"),
            ("#3D4B5E", "#B8C4D8"),
            ("#1565C0", "#6EB5FF"),
            ("#A64D00", "#FFB347"),
            ("#4338CA", "#9AA4FF"),
            ("#0F766E", "#4DE0D6"),
            ("#6D28D9", "#C49BFF"),
            ("#047857", "#4ADE80"),
            ("#BE185D", "#FF7AC6"),
        ];
        let base = self.svg_markup();
        if high_contrast {
            let mut out = base.to_owned();
            for (light_hex, _) in PALETTE_SWAPS {
                out = out.replace(light_hex, "currentColor");
            }
            return out;
        }
        if !dark_mode {
            return base.to_owned();
        }
        let mut out = base.to_owned();
        for (light_hex, dark_hex) in PALETTE_SWAPS {
            out = out.replace(light_hex, dark_hex);
        }
        out
    }

    fn data_uri_for_mode(self, dark_mode: bool, high_contrast: bool) -> &'static str {
        static URIS: [OnceLock<String>; 14 * 3] = [const { OnceLock::new() }; 14 * 3];
        let mode_slot = if high_contrast {
            2
        } else if dark_mode {
            1
        } else {
            0
        };
        let slot = self.index() * 3 + mode_slot;
        URIS[slot]
            .get_or_init(|| {
                let markup = self.svg_markup_for_mode(dark_mode, high_contrast);
                let encoded = base64_encode(markup.as_bytes(), Base64Variant::Standard);
                format!("data:image/svg+xml;base64,{encoded}")
            })
            .as_str()
    }

    #[cfg(test)]
    fn data_uri(self) -> &'static str {
        self.data_uri_for_mode(false, false)
    }
}

/// Removes shared leading indentation and trims surrounding blank lines from `text` (Zed Copy Trimmed).
#[must_use]
pub(crate) fn trim_and_dedent_selection(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return text.trim().to_owned();
    }
    let min_indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count()
        })
        .min()
        .unwrap_or(0);
    let dedented: Vec<&str> = lines
        .iter()
        .map(|line| {
            if line.len() >= min_indent && line.is_char_boundary(min_indent) {
                &line[min_indent..]
            } else {
                line.trim_start()
            }
        })
        .collect();
    dedented.join("\n").trim().to_owned()
}

/// Strips enclosing block-comment delimiters (`/* ... */`, `<!-- ... -->`, `{- ... -}`,
/// `(* ... *)`) from `text` while preserving outer leading/trailing whitespace.
///
/// Returns `None` if `text` is not wrapped in a recognized block comment pair.
#[must_use]
pub(crate) fn uncomment_block_text(text: &str) -> Option<String> {
    let lead_len = text.len() - text.trim_start().len();
    let trimmed_end = text.trim_end();
    let trail_len = text.len() - trimmed_end.len();
    if lead_len + trail_len >= text.len() {
        return None;
    }
    let lead = &text[..lead_len];
    let trail = &text[text.len() - trail_len..];
    let core = &text[lead_len..text.len() - trail_len];

    for (open, close) in [("/*", "*/"), ("<!--", "-->"), ("{-", "-}"), ("(*", "*)")] {
        if core.len() >= open.len() + close.len() && core.starts_with(open) && core.ends_with(close)
        {
            let inner = &core[open.len()..core.len() - close.len()];
            let inner = inner
                .strip_prefix(' ')
                .and_then(|s| s.strip_suffix(' '))
                .unwrap_or(inner);
            return Some(format!("{lead}{inner}{trail}"));
        }
    }
    None
}

/// Resolves a candidate file path selected in the editor (stripping quotes, backticks, angle
/// brackets, and trailing `:line` / `:line:col` suffixes) against `active_dir` and `ws_root`.
#[must_use]
pub(crate) fn resolve_selected_file_path(
    raw: &str,
    active_dir: Option<&Path>,
    ws_root: &Path,
) -> Option<PathBuf> {
    let cleaned = raw.trim().trim_matches(|c| {
        matches!(
            c,
            '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '[' | ']' | ',' | ';'
        )
    });
    if cleaned.is_empty() || cleaned.contains('\n') || cleaned.contains('\r') {
        return None;
    }

    // Strip optional trailing `:line` or `:line:col` while preserving Windows drive prefixes (`C:\...`).
    let mut candidates = vec![cleaned];
    if let Some((head, tail)) = cleaned.rsplit_once(':')
        && !tail.is_empty()
        && tail.chars().all(|c| c.is_ascii_digit())
    {
        candidates.push(head);
        if let Some((head2, tail2)) = head.rsplit_once(':')
            && !tail2.is_empty()
            && tail2.chars().all(|c| c.is_ascii_digit())
        {
            candidates.push(head2);
        }
    }

    for cand in candidates {
        let p = Path::new(cand);
        if p.is_absolute() && p.is_file() {
            return Some(p.to_path_buf());
        }
        if let Some(dir) = active_dir {
            let rel = dir.join(p);
            if rel.is_file() {
                return Some(rel);
            }
        }
        let ws_rel = ws_root.join(p);
        if ws_rel.is_file() {
            return Some(ws_rel);
        }
    }
    None
}

/// Formats a crisp human-readable word/character/line/sentence breakdown for a selection or buffer.
#[must_use]
pub(crate) fn format_selection_count_summary(scope: &str, text: &str) -> String {
    let words = text.split_whitespace().count();
    let chars = text.chars().count();
    let chars_no_ws = text.chars().filter(|c| !c.is_whitespace()).count();
    let lines = if text.is_empty() {
        0
    } else {
        text.lines().count().max(1)
    };
    let sentences = text
        .split(['.', '!', '?'])
        .filter(|seg| seg.chars().any(char::is_alphanumeric))
        .count();
    let w_lbl = if words == 1 { "word" } else { "words" };
    let l_lbl = if lines == 1 { "line" } else { "lines" };
    let s_lbl = if sentences == 1 {
        "sentence"
    } else {
        "sentences"
    };
    format!(
        "{scope}: {words} {w_lbl} | {chars} chars ({chars_no_ws} no-space) | {lines} {l_lbl} | {sentences} {s_lbl}"
    )
}

/// Computes the cascading flyout `(left_x, top_y)` anchored beside `main_x`/`main_y`, automatically
/// flipping to the left edge if opening rightward would clip outside `viewport_w`.
#[must_use]
pub(crate) fn compute_submenu_anchor(
    main_x: f32,
    main_y: f32,
    row_y_offset: f32,
    viewport_w: f32,
    viewport_h: f32,
    sub_h: f32,
) -> (f32, f32) {
    let vw = viewport_w.max(640.0);
    let vh = viewport_h.max(480.0);
    let right_x = main_x + MAIN_MENU_WIDTH_PX - SUBMENU_GAP_PX;
    let sub_x = if right_x + SUBMENU_WIDTH_PX + 12.0 <= vw {
        right_x
    } else {
        (main_x - SUBMENU_WIDTH_PX + SUBMENU_GAP_PX).max(12.0)
    };
    let raw_y = main_y + row_y_offset;
    let max_y = (vh - sub_h - 14.0).max(36.0);
    let sub_y = raw_y.clamp(36.0, max_y);
    (sub_x, sub_y)
}

/// Style token swatch metadata shared by `Style all occurrences of token >`, `Style one token >`,
/// and `Clear style >` cascading submenus.
const STYLE_SLOTS: [(u8, &str, Hsla); 5] = [
    (
        1,
        "Using 1st Style (Cyan)",
        hsla(192.0 / 360.0, 0.85, 0.45, 1.0),
    ),
    (
        2,
        "Using 2nd Style (Amber)",
        hsla(38.0 / 360.0, 0.92, 0.48, 1.0),
    ),
    (
        3,
        "Using 3rd Style (Rose)",
        hsla(346.0 / 360.0, 0.82, 0.54, 1.0),
    ),
    (
        4,
        "Using 4th Style (Violet)",
        hsla(270.0 / 360.0, 0.80, 0.58, 1.0),
    ),
    (
        5,
        "Using 5th Style (Emerald)",
        hsla(146.0 / 360.0, 0.72, 0.42, 1.0),
    ),
];

/// Renders the Notepad++-style cascading floating editor right-click context menu.
#[allow(clippy::too_many_lines)]
pub(crate) fn editor_context_menu_view(
    state: Signal<EditorContextMenuState>,
    on_action: impl Fn(ContextMenuAction) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let snap = state.get_untracked();
    let vw = if snap.viewport_w > 100.0 {
        snap.viewport_w
    } else {
        1360.0
    };
    let vh = if snap.viewport_h > 100.0 {
        snap.viewport_h
    } else {
        860.0
    };
    let has_sel = snap.has_selection;
    let codemap_on = snap.codemap_visible;
    let has_spell = snap.misspelled_word.is_some();
    let has_doc_format = snap.is_typst || snap.is_markdown;
    let est_rows =
        21.0 + if has_spell {
            (snap.suggestions.len().min(4) + 3) as f32
        } else {
            0.0
        } + if has_doc_format { 1.0 } else { 0.0 };
    let est_menu_h = (est_rows * 25.0 + 56.0).min(vh - 48.0);
    let left_x = snap
        .x
        .clamp(12.0, (vw - MAIN_MENU_WIDTH_PX - 12.0).max(12.0));
    let top_y = snap.y.clamp(38.0, (vh - est_menu_h - 14.0).max(38.0));

    let active_submenu: Signal<Option<(SubmenuKind, f32)>> = signal(None);
    let clear_sub = move || active_submenu.set(None);
    let open_sub = move |kind: SubmenuKind, y_off: f32| {
        active_submenu.set(Some((kind, y_off)));
    };

    let spell_offset_px = if has_spell {
        (snap.suggestions.len().min(4) + 2) as f32 * 25.0 + 12.0
    } else {
        0.0
    };
    let begin_select_label = match snap.begin_select_anchor {
        Some((ln, col)) => format!("End Select (from Ln {ln}:{col})"),
        None => "Begin/End Select".to_owned(),
    };
    let count_badge = if has_sel {
        format!("{}w | {}ch", snap.selection_words, snap.selection_chars)
    } else {
        String::new()
    };

    // Build main compact menu items (exact Notepad++ visual rhythm + requested prose tools).
    let mut main_list = view().flex_col().p(px(4.0)).gap(px(1.0));

    // 0. Live Offline Spell-Check Quick Fixes (only shown when right-clicked a misspelled word)
    if let Some(span) = snap.misspelled_word.clone() {
        let word_for_add = span.word.clone();
        let word_for_ignore = span.word.clone();
        for cand in snap.suggestions.iter().take(4) {
            let span_c = span.clone();
            let repl = cand.clone();
            let label = format!("Replace with \"{cand}\"");
            main_list = main_list.child(leaf_row_dynamic(
                Some(MenuIcon::SpellFix),
                label,
                String::new(),
                None,
                clear_sub,
                move || {
                    on_action(ContextMenuAction::ReplaceWord {
                        span: span_c.clone(),
                        replacement: repl.clone(),
                    });
                },
            ));
        }
        main_list = main_list
            .child(leaf_row_dynamic(
                None,
                format!("Add \"{word_for_add}\" to Dictionary"),
                String::new(),
                None,
                clear_sub,
                move || {
                    on_action(ContextMenuAction::AddToDictionary(word_for_add.clone()));
                },
            ))
            .child(leaf_row_dynamic(
                None,
                format!("Ignore \"{word_for_ignore}\""),
                String::new(),
                None,
                clear_sub,
                move || {
                    on_action(ContextMenuAction::IgnoreWord(word_for_ignore.clone()));
                },
            ))
            .child(menu_divider());
    }

    // 1. Core Clipboard & Selection (exact Notepad++ top 6)
    main_list = main_list
        .child(leaf_row_with_disabled(
            Some(MenuIcon::Cut),
            "Cut",
            "Ctrl+X",
            None,
            !has_sel,
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::Cut)),
        ))
        .child(leaf_row_with_disabled(
            Some(MenuIcon::Copy),
            "Copy",
            "Ctrl+C",
            None,
            !has_sel,
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::Copy)),
        ))
        .child(leaf_row(
            Some(MenuIcon::Paste),
            "Paste",
            "Ctrl+V",
            None,
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::Paste)),
        ))
        .child(leaf_row_with_disabled(
            Some(MenuIcon::Delete),
            "Delete",
            "Del",
            None,
            !has_sel,
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::DeleteForward)),
        ))
        .child(leaf_row(
            Some(MenuIcon::SelectAll),
            "Select All",
            "Ctrl+A",
            None,
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::SelectAll)),
        ))
        .child(leaf_row_dynamic(
            Some(MenuIcon::BeginSelect),
            begin_select_label,
            String::new(),
            Some("ctx-begin-end-select"),
            clear_sub,
            move || on_action(ContextMenuAction::BeginEndSelect),
        ))
        .child(menu_divider())
        // 2. Notepad++ 5-Color Style Token Cascading Submenus (`>`)
        .child(submenu_trigger_row(
            "Style all occurrences of token",
            "ctx-sub-style-all",
            SubmenuKind::StyleAll,
            spell_offset_px + 158.0,
            active_submenu,
            open_sub,
        ))
        .child(submenu_trigger_row(
            "Style one token",
            "ctx-sub-style-one",
            SubmenuKind::StyleOne,
            spell_offset_px + 184.0,
            active_submenu,
            open_sub,
        ))
        .child(submenu_trigger_row(
            "Clear style",
            "ctx-sub-clear-style",
            SubmenuKind::ClearStyle,
            spell_offset_px + 210.0,
            active_submenu,
            open_sub,
        ))
        .child(menu_divider())
        // 3. Cascading Plugin, Text & Selection/Code Submenus (`>`)
        .child(submenu_trigger_row(
            "Plugin commands",
            "ctx-sub-plugin-commands",
            SubmenuKind::PluginCommands,
            spell_offset_px + 244.0,
            active_submenu,
            open_sub,
        ))
        .child(submenu_trigger_row(
            "Text & Line Tools",
            "ctx-sub-text-lines",
            SubmenuKind::TextAndLines,
            spell_offset_px + 270.0,
            active_submenu,
            open_sub,
        ))
        .child(submenu_trigger_row(
            "Selection & Code",
            "ctx-sub-selection-code",
            SubmenuKind::SelectionAndCode,
            spell_offset_px + 296.0,
            active_submenu,
            open_sub,
        ));

    if snap.is_typst {
        main_list = main_list.child(submenu_trigger_row(
            "Typst Format & Tools",
            "ctx-sub-doc-format",
            SubmenuKind::DocFormat,
            spell_offset_px + 322.0,
            active_submenu,
            open_sub,
        ));
    } else if snap.is_markdown {
        main_list = main_list.child(submenu_trigger_row(
            "Markdown Format & Tools",
            "ctx-sub-doc-format",
            SubmenuKind::DocFormat,
            spell_offset_px + 322.0,
            active_submenu,
            open_sub,
        ));
    }

    // 4. Direct Case Transforms & Word Count (Notepad++ + Title Case, Sentence case, Word Count)
    main_list = main_list
        .child(menu_divider())
        .child(leaf_row(
            Some(MenuIcon::Uppercase),
            "UPPERCASE",
            "",
            Some("ctx-uppercase"),
            clear_sub,
            move || on_action(ContextMenuAction::ShellCmd(CommandId::TransformUppercase)),
        ))
        .child(leaf_row(
            Some(MenuIcon::Lowercase),
            "lowercase",
            "",
            Some("ctx-lowercase"),
            clear_sub,
            move || on_action(ContextMenuAction::ShellCmd(CommandId::TransformLowercase)),
        ))
        .child(leaf_row(
            Some(MenuIcon::TitleCase),
            "Title Case",
            "",
            Some("ctx-title-case"),
            clear_sub,
            move || on_action(ContextMenuAction::ShellCmd(CommandId::TransformTitleCase)),
        ))
        .child(leaf_row(
            Some(MenuIcon::SentenceCase),
            "Sentence case",
            "",
            Some("ctx-sentence-case"),
            clear_sub,
            move || {
                on_action(ContextMenuAction::ShellCmd(
                    CommandId::TransformSentenceCase,
                ))
            },
        ))
        .child(leaf_row_dynamic(
            Some(MenuIcon::WordCount),
            "Count Selected Words".to_owned(),
            count_badge,
            Some("ctx-count-selected-words"),
            clear_sub,
            move || on_action(ContextMenuAction::CountSelectedWords),
        ))
        .child(menu_divider())
        // 5. File & Internet Search (exact Notepad++ grouping)
        .child(leaf_row(
            None,
            "Open File",
            "",
            Some("ctx-open-file"),
            clear_sub,
            move || on_action(ContextMenuAction::OpenSelectedFile),
        ))
        .child(leaf_row(
            None,
            "Search on Internet",
            "",
            Some("ctx-search-internet"),
            clear_sub,
            move || on_action(ContextMenuAction::SearchSelectionOnWeb),
        ))
        .child(menu_divider())
        // 6. Single-Line & Block Comments (exact Notepad++ grouping)
        .child(leaf_row(
            None,
            "Toggle Single Line Comment",
            "Ctrl+/",
            None,
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::ToggleComment)),
        ))
        .child(leaf_row(
            None,
            "Block Comment",
            "Alt+Shift+A",
            None,
            clear_sub,
            move || {
                on_action(ContextMenuAction::EditorCmd(
                    EditorCommand::ToggleBlockComment,
                ));
            },
        ))
        .child(leaf_row(
            None,
            "Block Uncomment",
            "",
            Some("ctx-block-uncomment"),
            clear_sub,
            move || on_action(ContextMenuAction::BlockUncomment),
        ))
        .child(menu_divider())
        // 7. Hide Lines & Code Map Toggle
        .child(leaf_row(
            Some(MenuIcon::HideLines),
            "Hide Lines",
            "Ctrl+Shift+[",
            Some("ctx-hide-lines"),
            clear_sub,
            move || on_action(ContextMenuAction::EditorCmd(EditorCommand::Fold)),
        ))
        .child(leaf_row(
            Some(MenuIcon::CodeMap),
            if codemap_on {
                "Hide Code Map"
            } else {
                "Show Code Map"
            },
            "Alt+Shift+N",
            Some("ctx-toggle-codemap"),
            clear_sub,
            move || on_action(ContextMenuAction::ShellCmd(CommandId::ToggleMinimap)),
        ));

    let is_typst = snap.is_typst;
    let is_markdown = snap.is_markdown;

    view()
        .test_id("editor-context-menu-backdrop")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        // Transparent click-outside layer
        .child(
            button()
                .accessibility_label("Dismiss Context Menu")
                .on_press(on_close)
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        // Main Notepad++-style floating menu card
        .child(
            view()
                .test_id("editor-context-menu")
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(MAIN_MENU_WIDTH_PX))
                .max_h(px((vh - 52.0).max(260.0)))
                .flex_col()
                .overflow_hidden()
                .rounded(px(8.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    scroll()
                        .smooth_wheel(true)
                        .flex_1()
                        .min_h(px(0.0))
                        .child(main_list),
                ),
        )
        // Cascading right-hand (or auto-flipped left-hand) flyout submenu
        .child(dynamic(move || {
            let Some((kind, row_y_off)) = active_submenu.get() else {
                return view().w(px(0.0)).h(px(0.0)).into_element();
            };
            let est_sub_h = match kind {
                SubmenuKind::StyleAll | SubmenuKind::StyleOne => 152.0,
                SubmenuKind::ClearStyle => 190.0,
                SubmenuKind::PluginCommands => 340.0,
                SubmenuKind::TextAndLines => 440.0,
                SubmenuKind::SelectionAndCode => 440.0,
                SubmenuKind::DocFormat => 380.0,
            };
            let (sub_x, sub_y) =
                compute_submenu_anchor(left_x, top_y, row_y_off, vw, vh, est_sub_h);

            let body = build_submenu_body(kind, has_sel, is_typst, is_markdown, on_action);

            view()
                .test_id("editor-context-submenu")
                .absolute()
                .left(px(sub_x))
                .top(px(sub_y))
                .w(px(SUBMENU_WIDTH_PX))
                .max_h(px((vh - 56.0).max(240.0)))
                .flex_col()
                .overflow_hidden()
                .rounded(px(8.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    scroll()
                        .smooth_wheel(true)
                        .flex_1()
                        .min_h(px(0.0))
                        .child(body),
                )
                .into_element()
        }))
}

#[allow(clippy::too_many_lines)]
fn build_submenu_body(
    kind: SubmenuKind,
    has_sel: bool,
    is_typst: bool,
    is_markdown: bool,
    on_action: impl Fn(ContextMenuAction) + Copy + 'static,
) -> impl IntoElement {
    let mut list = view().flex_col().p(px(4.0)).gap(px(1.0));
    match kind {
        SubmenuKind::StyleAll => {
            for (slot, label, tint) in STYLE_SLOTS {
                list = list.child(swatch_row(label, tint, move || {
                    on_action(ContextMenuAction::StyleTokenSlot(slot));
                }));
            }
        }
        SubmenuKind::StyleOne => {
            for (slot, label, tint) in STYLE_SLOTS {
                list = list.child(swatch_row(label, tint, move || {
                    on_action(ContextMenuAction::StyleOneTokenSlot(slot));
                }));
            }
        }
        SubmenuKind::ClearStyle => {
            for (slot, label, tint) in [
                (1_u8, "Clear 1st Style (Cyan)", STYLE_SLOTS[0].2),
                (2_u8, "Clear 2nd Style (Amber)", STYLE_SLOTS[1].2),
                (3_u8, "Clear 3rd Style (Rose)", STYLE_SLOTS[2].2),
                (4_u8, "Clear 4th Style (Violet)", STYLE_SLOTS[3].2),
                (5_u8, "Clear 5th Style (Emerald)", STYLE_SLOTS[4].2),
            ] {
                list = list.child(swatch_row(label, tint, move || {
                    on_action(ContextMenuAction::ClearStyleTokenSlot(slot));
                }));
            }
            list =
                list.child(menu_divider())
                    .child(sub_leaf_row("Clear all styles", "", move || {
                        on_action(ContextMenuAction::ClearAllStyleTokens);
                    }));
        }
        SubmenuKind::PluginCommands => {
            list = list
                .child(sub_leaf_row("Base64 Encode", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::Base64EncodeText));
                }))
                .child(sub_leaf_row("Base64 Decode", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::Base64DecodeText));
                }))
                .child(sub_leaf_row(
                    "Copy Text with Syntax Highlighting",
                    "",
                    move || {
                        on_action(ContextMenuAction::CopyWithSyntaxHighlighting);
                    },
                ))
                .child(sub_leaf_row("Copy Trimmed", "", move || {
                    on_action(ContextMenuAction::CopyTrimmedSelection);
                }))
                .child(menu_divider())
                .child(sub_leaf_row("URL Encode", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::UrlEncodeText));
                }))
                .child(sub_leaf_row("URL Decode", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::UrlDecodeText));
                }))
                .child(sub_leaf_row("HTML Escape", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::HtmlEscapeText));
                }))
                .child(sub_leaf_row("HTML Unescape", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::HtmlUnescapeText));
                }))
                .child(sub_leaf_row("Format JSON (Pretty)", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::FormatJsonBuffer));
                }))
                .child(sub_leaf_row("Minify JSON", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::MinifyJsonBuffer));
                }))
                .child(sub_leaf_row("SHA-256 Hash", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::Sha256HashText));
                }))
                .child(menu_divider())
                .child(sub_leaf_row(
                    "Insert Date, Time & Week...",
                    "Alt+Shift+D",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::OpenInsertDateTimeModal,
                        ));
                    },
                ))
                .child(sub_leaf_row(
                    "Quick Insert Date & Time",
                    "Ctrl+Shift+Alt+D",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::QuickInsertDateTime));
                    },
                ))
                .child(sub_leaf_row(
                    "Pick Color at Cursor...",
                    "Ctrl+Alt+C",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstPickColor));
                    },
                ));
        }
        SubmenuKind::TextAndLines => {
            list = list
                .child(sub_leaf_row("camelCase", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TransformCamelCase));
                }))
                .child(sub_leaf_row("PascalCase", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TransformPascalCase));
                }))
                .child(sub_leaf_row("snake_case", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TransformSnakeCase));
                }))
                .child(sub_leaf_row("kebab-case", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TransformKebabCase));
                }))
                .child(sub_leaf_row("CONSTANT_CASE", "", move || {
                    on_action(ContextMenuAction::ShellCmd(
                        CommandId::TransformConstantCase,
                    ));
                }))
                .child(sub_leaf_row("Invert Case", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TransformInvertCase));
                }))
                .child(menu_divider())
                .child(sub_leaf_row("Sort Lines A -> Z", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::SortLinesAscending));
                }))
                .child(sub_leaf_row("Sort Lines Z -> A", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::SortLinesDescending));
                }))
                .child(sub_leaf_row("Sort Lines Numeric", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::SortLinesNumeric));
                }))
                .child(sub_leaf_row("Remove Duplicate Lines", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::DeduplicateLines));
                }))
                .child(sub_leaf_row("Remove Empty Lines", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::RemoveEmptyLines));
                }))
                .child(sub_leaf_row("Reverse Lines", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::ReverseLines));
                }))
                .child(sub_leaf_row("Join Lines", "Ctrl+Alt+J", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::JoinLines));
                }))
                .child(sub_leaf_row("Wrap Lines at 80 Columns", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::WrapLines80));
                }))
                .child(sub_leaf_row(
                    "Trim Trailing Whitespace",
                    "Ctrl+K X",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::TrimTrailingWhitespace,
                        ));
                    },
                ))
                .child(sub_leaf_row("Collapse Extra Spaces", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::CollapseWhitespace));
                }))
                .child(sub_leaf_row("Number Lines (1. 2. 3.)", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::NumberLines));
                }))
                .child(sub_leaf_row("Smart Curly Quotes", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::SmartQuotes));
                }))
                .child(sub_leaf_row("Straighten Quotes", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::StraightenQuotes));
                }))
                .child(sub_leaf_row("Slugify (url-friendly)", "", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::SlugifyText));
                }));
        }
        SubmenuKind::SelectionAndCode => {
            if has_sel {
                list = list
                    .child(sub_leaf_row(
                        "Find Selection in File",
                        "Ctrl+F",
                        move || {
                            on_action(ContextMenuAction::FindSelectionInFile);
                        },
                    ))
                    .child(sub_leaf_row(
                        "Search Selection in Project",
                        "Alt+Shift+P",
                        move || {
                            on_action(ContextMenuAction::SearchSelectionInProject);
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .px(px(8.0))
                            .py(px(4.0))
                            .child(
                                text("Surround:")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(compact_chip(
                                "( )",
                                "Surround with parentheses",
                                move || {
                                    on_action(ContextMenuAction::SurroundWith('('));
                                },
                            ))
                            .child(compact_chip(
                                "\" \"",
                                "Surround with double quotes",
                                move || {
                                    on_action(ContextMenuAction::SurroundWith('"'));
                                },
                            ))
                            .child(compact_chip("` `", "Surround with backticks", move || {
                                on_action(ContextMenuAction::SurroundWith('`'));
                            }))
                            .child(compact_chip(
                                "[ ]",
                                "Surround with square brackets",
                                move || {
                                    on_action(ContextMenuAction::SurroundWith('['));
                                },
                            ))
                            .child(compact_chip(
                                "{ }",
                                "Surround with curly braces",
                                move || {
                                    on_action(ContextMenuAction::SurroundWith('{'));
                                },
                            )),
                    )
                    .child(menu_divider());
            }
            list = list
                .child(sub_leaf_row("Add Next Occurrence", "Ctrl+D", move || {
                    on_action(ContextMenuAction::EditorCmd(
                        EditorCommand::SelectNextOccurrence,
                    ));
                }))
                .child(sub_leaf_row(
                    "Change All Occurrences",
                    "Ctrl+Shift+L",
                    move || {
                        on_action(ContextMenuAction::EditorCmd(
                            EditorCommand::SelectAllOccurrences,
                        ));
                    },
                ))
                .child(sub_leaf_row(
                    "Expand Selection",
                    "Alt+Shift+Right",
                    move || {
                        on_action(ContextMenuAction::EditorCmd(EditorCommand::ExpandSelection));
                    },
                ))
                .child(sub_leaf_row(
                    "Shrink Selection",
                    "Alt+Shift+Left",
                    move || {
                        on_action(ContextMenuAction::EditorCmd(EditorCommand::ShrinkSelection));
                    },
                ))
                .child(sub_leaf_row(
                    "Split Selection into Lines",
                    "Alt+Shift+I",
                    move || {
                        on_action(ContextMenuAction::EditorCmd(
                            EditorCommand::SplitSelectionIntoLines,
                        ));
                    },
                ))
                .child(sub_leaf_row("Select Line", "Ctrl+L", move || {
                    on_action(ContextMenuAction::EditorCmd(EditorCommand::SelectLine));
                }))
                .child(sub_leaf_row(
                    "Duplicate Line Down",
                    "Alt+Shift+Down",
                    move || {
                        on_action(ContextMenuAction::EditorCmd(
                            EditorCommand::DuplicateLinesDown,
                        ));
                    },
                ))
                .child(sub_leaf_row("Unfold Region", "Ctrl+Shift+]", move || {
                    on_action(ContextMenuAction::EditorCmd(EditorCommand::Unfold));
                }))
                .child(menu_divider())
                .child(sub_leaf_row("Go to Definition", "F12", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TypstGoToDefinition));
                }))
                .child(sub_leaf_row("Peek Definition", "Alt+F12", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::PeekDefinition));
                }))
                .child(sub_leaf_row(
                    "Find All References",
                    "Shift+F12",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstFindReferences));
                    },
                ))
                .child(sub_leaf_row("Rename Symbol", "Shift+F2", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::TypstRenameSymbol));
                }))
                .child(sub_leaf_row(
                    "Code Actions / Quick Fixes",
                    "Ctrl+.",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstCodeActions));
                    },
                ))
                .child(sub_leaf_row("Format Document", "Alt+Shift+F", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::FormatTypstDocument));
                }))
                .child(menu_divider())
                .child(sub_leaf_row("Peek Inline Diff Hunk", "Alt+F3", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::ToggleInlineDiffHunk));
                }))
                .child(sub_leaf_row(
                    "Side-by-Side Split Diff...",
                    "Ctrl+Alt+V",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::OpenSplitDiff));
                    },
                ))
                .child(sub_leaf_row(
                    "Local History & Timeline...",
                    "Alt+Shift+Y",
                    move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::OpenFileTimeline));
                    },
                ))
                .child(sub_leaf_row("Copy File Path", "Ctrl+K L", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::CopyFilePath));
                }))
                .child(sub_leaf_row("Toggle Live Spell Check", "F7", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::ToggleSpellCheck));
                }))
                .child(sub_leaf_row("Toggle Word Wrap", "Alt+Z", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::ToggleWordWrap));
                }))
                .child(sub_leaf_row("Go to Line...", "Ctrl+G", move || {
                    on_action(ContextMenuAction::ShellCmd(CommandId::OpenGoToLine));
                }));
        }
        SubmenuKind::DocFormat => {
            if is_typst {
                list = list
                    .child(sub_leaf_row("Bold (*...*)", "Ctrl+B", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleBold));
                    }))
                    .child(sub_leaf_row("Italic (_..._)", "Ctrl+I", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleItalic));
                    }))
                    .child(sub_leaf_row(
                        "Underline (#underline[...])",
                        "Ctrl+U",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleUnderline));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Highlight (#highlight[...])",
                        "Ctrl+Shift+H",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleHighlight));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Strikethrough (#strike)",
                        "Alt+S",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleStrike));
                        },
                    ))
                    .child(sub_leaf_row("Inline Code (`...`)", "Ctrl+E", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::TypstToggleInlineCode,
                        ));
                    }))
                    .child(sub_leaf_row("Inline Math ($...$)", "Ctrl+M", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstInsertMath));
                    }))
                    .child(sub_leaf_row(
                        "Display Math Block",
                        "Alt+Shift+E",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::DocToggleDisplayMath));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Insert / Wrap Link",
                        "Alt+Shift+K",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::DocInsertLink));
                        },
                    ))
                    .child(sub_leaf_row("Blockquote", "Alt+Shift+Q", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::DocToggleBlockquote));
                    }))
                    .child(sub_leaf_row("Task Checkbox", "Alt+C", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::DocToggleTaskCheckbox,
                        ));
                    }))
                    .child(sub_leaf_row(
                        "Fenced Code Block",
                        "Alt+Shift+O",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::DocToggleCodeBlock));
                        },
                    ))
                    .child(sub_leaf_row("Insert Matrix", "Ctrl+Alt+M", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstInsertMatrix));
                    }))
                    .child(sub_leaf_row("Paste Image from Clipboard", "", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::TypstPasteClipboardImage,
                        ));
                    }))
                    .child(sub_leaf_row("Add Review Comment", "", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::TypstAddReviewComment,
                        ));
                    }));
            } else if is_markdown {
                list = list
                    .child(sub_leaf_row("Bold (**...**)", "Ctrl+B", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleBold));
                    }))
                    .child(sub_leaf_row("Italic (*...*)", "Ctrl+I", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleItalic));
                    }))
                    .child(sub_leaf_row(
                        "Underline (<u>...</u>)",
                        "Ctrl+U",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleUnderline));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Highlight (==...==)",
                        "Ctrl+Shift+H",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleHighlight));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Strikethrough (~~...~~)",
                        "Alt+S",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstToggleStrike));
                        },
                    ))
                    .child(sub_leaf_row("Inline Code (`...`)", "Ctrl+E", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::TypstToggleInlineCode,
                        ));
                    }))
                    .child(sub_leaf_row("Inline Math ($...$)", "Ctrl+M", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstInsertMath));
                    }))
                    .child(sub_leaf_row(
                        "Display Math ($$...$$)",
                        "Alt+Shift+E",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::DocToggleDisplayMath));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Insert / Wrap Link",
                        "Alt+Shift+K",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::DocInsertLink));
                        },
                    ))
                    .child(sub_leaf_row("Task Checkbox", "Alt+C", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::DocToggleTaskCheckbox,
                        ));
                    }))
                    .child(sub_leaf_row("Blockquote (> )", "Alt+Shift+Q", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::DocToggleBlockquote));
                    }))
                    .child(sub_leaf_row(
                        "Fenced Code Block",
                        "Alt+Shift+O",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::DocToggleCodeBlock));
                        },
                    ))
                    .child(sub_leaf_row("Cycle List", "Alt+Shift+L", move || {
                        on_action(ContextMenuAction::ShellCmd(CommandId::TypstCycleList));
                    }))
                    .child(sub_leaf_row(
                        "Increase Heading (#)",
                        "Ctrl+Shift+]",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(CommandId::TypstHeadingUp));
                        },
                    ))
                    .child(sub_leaf_row(
                        "Horizontal Rule (---)",
                        "Alt+Shift+R",
                        move || {
                            on_action(ContextMenuAction::ShellCmd(
                                CommandId::DocInsertHorizontalRule,
                            ));
                        },
                    ))
                    .child(sub_leaf_row("Paste Image from Clipboard", "", move || {
                        on_action(ContextMenuAction::ShellCmd(
                            CommandId::TypstPasteClipboardImage,
                        ));
                    }));
            }
        }
    }
    list
}

fn gutter_icon_slot(icon: Option<MenuIcon>) -> impl IntoElement {
    let slot = view()
        .w(px(22.0))
        .h(px(16.0))
        .flex_shrink(0.0)
        .items_center()
        .justify_center();
    if let Some(ic) = icon {
        slot.child(
            svg(move || {
                let _ = theme();
                let hc = ecclesia_ui::theme::is_high_contrast();
                let is_dark = dark();
                SharedString::from(ic.data_uri_for_mode(is_dark, hc))
            })
            .w(px(15.0))
            .h(px(15.0))
            .flex_shrink(0.0)
            .text_color(move || theme().popover_foreground),
        )
    } else {
        slot
    }
}

fn leaf_row(
    icon: Option<MenuIcon>,
    label: &'static str,
    shortcut: &'static str,
    test_id: Option<&'static str>,
    on_hover: impl Fn() + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    leaf_row_with_disabled(icon, label, shortcut, test_id, false, on_hover, on_press)
}

fn leaf_row_with_disabled(
    icon: Option<MenuIcon>,
    label: &'static str,
    shortcut: &'static str,
    test_id: Option<&'static str>,
    disabled: bool,
    on_hover: impl Fn() + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = button()
        .accessibility_label(label)
        .disabled(disabled)
        .cursor(Cursor::Pointer)
        .on_mouse_enter(move |_: &MouseEvent| on_hover())
        .on_press(on_press)
        .w_full()
        .px(px(7.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring));
    if let Some(tid) = test_id {
        btn = btn.test_id(tid);
    }
    btn.child(gutter_icon_slot(icon))
        .child(
            text(label)
                .text_size(px(12.5))
                .text_left()
                .truncate()
                .min_w(px(0.0))
                .flex_1()
                .text_color(move || theme().popover_foreground),
        )
        .child(when(
            move || !shortcut.is_empty(),
            move || {
                text(shortcut)
                    .text_size(px(10.5))
                    .flex_shrink(0.0)
                    .text_color(move || theme().muted_foreground)
            },
        ))
}

fn leaf_row_dynamic(
    icon: Option<MenuIcon>,
    label: String,
    badge: String,
    test_id: Option<&'static str>,
    on_hover: impl Fn() + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let has_badge = !badge.is_empty();
    let mut btn = button()
        .accessibility_label(label.clone())
        .cursor(Cursor::Pointer)
        .on_mouse_enter(move |_: &MouseEvent| on_hover())
        .on_press(on_press)
        .w_full()
        .px(px(7.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring));
    if let Some(tid) = test_id {
        btn = btn.test_id(tid);
    }
    btn.child(gutter_icon_slot(icon))
        .child(
            text(label)
                .text_size(px(12.5))
                .text_left()
                .truncate()
                .min_w(px(0.0))
                .flex_1()
                .text_color(move || theme().popover_foreground),
        )
        .child(when(
            move || has_badge,
            move || {
                view()
                    .flex_shrink(0.0)
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .bg(move || theme().muted)
                    .child(
                        text(badge.clone())
                            .text_size(px(10.5))
                            .tabular_nums()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
}

fn submenu_trigger_row(
    label: &'static str,
    test_id: &'static str,
    kind: SubmenuKind,
    y_offset: f32,
    active_submenu: Signal<Option<(SubmenuKind, f32)>>,
    on_open: impl Fn(SubmenuKind, f32) + Copy + 'static,
) -> impl IntoElement {
    let is_open = move || active_submenu.get().is_some_and(|(k, _)| k == kind);
    button()
        .test_id(test_id)
        .accessibility_label(label)
        .has_popup(true)
        .expanded(move || Some(is_open()))
        .cursor(Cursor::Pointer)
        .on_mouse_enter(move |_: &MouseEvent| on_open(kind, y_offset))
        .on_press(move || on_open(kind, y_offset))
        .w_full()
        .px(px(7.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .style_when(is_open, |s| s.bg(move || theme().accent))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(gutter_icon_slot(None))
        .child(
            text(label)
                .text_size(px(12.5))
                .text_left()
                .truncate()
                .min_w(px(0.0))
                .flex_1()
                .text_color(move || theme().popover_foreground),
        )
        .child(
            view()
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .child(icon_view_tinted(Icon::ChevronRight, 12.0, move || {
                    theme().muted_foreground
                })),
        )
}

fn sub_leaf_row(
    label: &'static str,
    shortcut: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .w_full()
        .px(px(10.0))
        .py(px(4.5))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(12.5))
                .text_left()
                .truncate()
                .min_w(px(0.0))
                .flex_1()
                .text_color(move || theme().popover_foreground),
        )
        .child(when(
            move || !shortcut.is_empty(),
            move || {
                text(shortcut)
                    .text_size(px(10.5))
                    .flex_shrink(0.0)
                    .text_color(move || theme().muted_foreground)
            },
        ))
}

fn swatch_row(
    label: &'static str,
    swatch_color: Hsla,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .w_full()
        .px(px(10.0))
        .py(px(4.5))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w(px(11.0))
                .h(px(11.0))
                .flex_shrink(0.0)
                .rounded(px(3.0))
                .bg(swatch_color),
        )
        .child(
            text(label)
                .text_size(px(12.5))
                .text_left()
                .truncate()
                .min_w(px(0.0))
                .flex_1()
                .text_color(move || theme().popover_foreground),
        )
}

fn compact_chip(
    label: &'static str,
    a11y_label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(a11y_label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

fn menu_heading(label: &'static str) -> impl IntoElement {
    text(label)
        .px(px(8.0))
        .pt(px(4.0))
        .pb(px(2.0))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn menu_divider() -> impl IntoElement {
    view()
        .my(px(3.0))
        .mx(px(6.0))
        .h(px(1.0))
        .bg(move || theme().border.opacity(0.8))
}

fn menu_item(
    label: &'static str,
    shortcut: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .w_full()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap_2()
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_left()
                .text_xs()
                .text_color(move || theme().popover_foreground),
        )
        .child(when(
            move || !shortcut.is_empty(),
            move || view().flex_shrink(0.0).child(keycap(shortcut)),
        ))
}

fn menu_item_dynamic(
    label: String,
    badge: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label.clone())
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .w_full()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap_2()
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_left()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().popover_foreground),
        )
        .child(when(
            move || !badge.is_empty(),
            move || view().flex_shrink(0.0).child(pill_badge(badge)),
        ))
}

/// Reactive state for the VS Code-style click / `Ctrl+.` Spell Quick-Fix popover.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SpellQuickFixState {
    /// Whether the quick-fix popover is visible.
    pub open: bool,
    /// Anchor X coordinate in root window points.
    pub x: f32,
    /// Anchor Y coordinate in root window points.
    pub y: f32,
    /// Active misspelled word and ranked replacement suggestions.
    pub issue: Option<SpellIssue>,
}

/// Action emitted by [`spell_quick_fix_popover_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpellQuickFixAction {
    /// Replace the misspelled word in-place with a chosen correction.
    Replace {
        /// Exact misspelled issue span to replace.
        issue: SpellIssue,
        /// Replacement text.
        replacement: String,
    },
    /// Permanently add the word to `.ecclesia/dictionary.txt`.
    AddToDictionary(String),
    /// Ignore the word for the remainder of this session.
    IgnoreForSession(String),
    /// Jump to the next misspelled word (`Shift+F7`).
    NextIssue,
    /// Dismiss the popover without editing.
    Close,
}

/// Clamps the Spell Quick-Fix popover (`304 x 340` max) cleanly inside the active window bounds.
#[must_use]
fn compute_spell_popover_anchor(x: f32, y: f32, viewport_w: f32, viewport_h: f32) -> (f32, f32) {
    let vw = if viewport_w > 100.0 {
        viewport_w
    } else {
        1280.0
    };
    let vh = if viewport_h > 100.0 {
        viewport_h
    } else {
        800.0
    };
    let left_x = x.clamp(12.0, (vw - 304.0 - 12.0).max(12.0));
    let top_y = y.clamp(42.0, (vh - 340.0 - 14.0).max(42.0));
    (left_x, top_y)
}

/// Renders the compact VS Code-style Spell Quick-Fix popover when the user clicks a misspelled
/// word or presses `Ctrl+.` on one.
pub(crate) fn spell_quick_fix_popover_view(
    state: Signal<SpellQuickFixState>,
    on_action: impl Fn(SpellQuickFixAction) + Copy + 'static,
) -> impl IntoElement {
    let snap = state.get_untracked();
    let Some(issue) = snap.issue else {
        return view().w(px(0.0)).h(px(0.0));
    };
    let anchor_x = snap.x;
    let anchor_y = snap.y;
    let viewport = signal((1280.0_f32, 800.0_f32));
    let word = issue.word.clone();
    let word_for_add = word.clone();
    let word_for_ignore = word.clone();
    let suggestions = issue.suggestions.clone();

    let mut content = view()
        .flex_col()
        .p(px(6.0))
        .gap(px(2.0))
        .child(menu_heading("SPELLING CORRECTIONS"));

    if suggestions.is_empty() {
        content = content.child(
            text("No dictionary suggestions available")
                .px(px(8.0))
                .py(px(4.0))
                .text_xs()
                .text_color(move || theme().muted_foreground),
        );
    } else {
        for cand in suggestions {
            let iss = issue.clone();
            let repl = cand.clone();
            let label = format!("Replace with \"{cand}\"");
            content = content.child(menu_item_dynamic(label, "Fix", move || {
                on_action(SpellQuickFixAction::Replace {
                    issue: iss.clone(),
                    replacement: repl.clone(),
                });
            }));
        }
    }

    let add_label = format!("Add \"{word_for_add}\" to Dictionary");
    let ignore_label = format!("Ignore \"{word_for_ignore}\" for Session");
    content = content
        .child(menu_divider())
        .child(menu_heading("DICTIONARY & NAVIGATION"))
        .child(menu_item_dynamic(add_label, "Dict", move || {
            on_action(SpellQuickFixAction::AddToDictionary(word_for_add.clone()));
        }))
        .child(menu_item_dynamic(ignore_label, "Skip", move || {
            on_action(SpellQuickFixAction::IgnoreForSession(
                word_for_ignore.clone(),
            ));
        }))
        .child(menu_item(
            "Jump to Next Misspelling",
            "Shift+F7",
            move || on_action(SpellQuickFixAction::NextIssue),
        ));

    view()
        .test_id("spell-quick-fix-backdrop")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .on_layout(move |b: &Bounds<Points>| {
            viewport.set((b.size.width.0.max(320.0), b.size.height.0.max(240.0)));
        })
        .child(
            button()
                .accessibility_label("Dismiss Spell Quick Fix")
                .on_press(move || on_action(SpellQuickFixAction::Close))
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        .child(
            view()
                .test_id("spell-quick-fix-popover")
                .absolute()
                .left(move || {
                    let (vw, vh) = viewport.get();
                    px(compute_spell_popover_anchor(anchor_x, anchor_y, vw, vh).0)
                })
                .top(move || {
                    let (vw, vh) = viewport.get();
                    px(compute_spell_popover_anchor(anchor_x, anchor_y, vw, vh).1)
                })
                .w(px(304.0))
                .max_h(move || {
                    let (_, vh) = viewport.get();
                    px((vh - 56.0).clamp(180.0, 340.0))
                })
                .flex_col()
                .overflow_hidden()
                .rounded(px(10.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_md()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            text(format!("Quick Fix: \"{word}\""))
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            button()
                                .accessibility_label("Close Spell Quick Fix")
                                .cursor(Cursor::Pointer)
                                .on_press(move || on_action(SpellQuickFixAction::Close))
                                .flex_shrink(0.0)
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .border_curve(BorderCurve::Continuous)
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    text("Esc")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(
                    scroll()
                        .smooth_wheel(true)
                        .flex_1()
                        .min_h(px(0.0))
                        .child(content),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_and_dedent_selection_removes_shared_indent() {
        let input = "\n    fn hello() {\n        println!(\"hi\");\n    }\n";
        assert_eq!(
            trim_and_dedent_selection(input),
            "fn hello() {\n    println!(\"hi\");\n}"
        );
    }

    #[test]
    fn uncomment_block_text_strips_supported_comment_delimiters() {
        assert_eq!(
            uncomment_block_text("  /* hello world */  ").as_deref(),
            Some("  hello world  ")
        );
        assert_eq!(
            uncomment_block_text("<!-- title -->").as_deref(),
            Some("title")
        );
        assert_eq!(uncomment_block_text("{- hs -}").as_deref(), Some("hs"));
        assert_eq!(uncomment_block_text("(* ml *)").as_deref(), Some("ml"));
        assert_eq!(uncomment_block_text("plain text"), None);
    }

    #[test]
    fn format_selection_count_summary_counts_words_chars_lines_and_sentences() {
        let out = format_selection_count_summary("Selection", "Hello world. Second sentence!");
        assert!(out.contains("4 words"));
        assert!(out.contains("29 chars"));
        assert!(out.contains("1 line"));
        assert!(out.contains("2 sentences"));
    }

    #[test]
    fn compute_submenu_anchor_opens_right_and_flips_left_near_right_edge() {
        let (rx, ry) = compute_submenu_anchor(200.0, 100.0, 180.0, 1360.0, 860.0, 220.0);
        assert!(
            rx > 200.0 + 250.0,
            "expected right-hand submenu, got x={rx}"
        );
        assert!((ry - 280.0).abs() < 0.5);

        let (lx, ly) = compute_submenu_anchor(1080.0, 500.0, 260.0, 1360.0, 860.0, 320.0);
        assert!(
            lx < 1080.0,
            "expected flipped left submenu near right edge, got x={lx}"
        );
        assert!(ly + 320.0 <= 860.0, "expected vertical clamp, got y={ly}");
    }

    #[test]
    fn all_14_context_menu_gutter_icons_parse_and_render_visible_pixels() {
        for icon in MenuIcon::ALL {
            let markup = icon.svg_markup();
            let drawing = nsh_core::svg::drawing(markup)
                .unwrap_or_else(|e| panic!("menu icon {icon:?} failed svg::drawing: {e}"));
            assert!(!drawing.ops.is_empty());
            let raster = nsh_core::svg::rasterize(markup.as_bytes(), 32)
                .unwrap_or_else(|e| panic!("menu icon {icon:?} failed rasterize: {e}"));
            let visible = raster
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 24)
                .count();
            assert!(
                visible > 24,
                "menu icon {icon:?} rendered too few pixels ({visible})"
            );
            assert!(icon.data_uri().starts_with("data:image/svg+xml;base64,"));
            let dark_svg = icon.svg_markup_for_mode(true, false);
            assert_ne!(markup, dark_svg);
            let hc_svg = icon.svg_markup_for_mode(false, true);
            assert!(hc_svg.contains("currentColor"));
        }
    }

    #[test]
    fn compute_spell_popover_anchor_clamps_to_narrow_and_standard_viewports() {
        let (x, y) = compute_spell_popover_anchor(1200.0, 760.0, 900.0, 600.0);
        assert!(x + 304.0 <= 900.0 - 11.5);
        assert!(y + 340.0 <= 600.0 - 13.5);
        let (dx, dy) = compute_spell_popover_anchor(1200.0, 760.0, 0.0, 0.0);
        assert!(dx + 304.0 <= 1280.0 - 11.5);
        assert!(dy + 340.0 <= 800.0 - 13.5);
    }
}
