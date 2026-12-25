#![forbid(unsafe_code)]
//! Interactive Markdown preview cards for fenced code blocks and GFM tables.
//!
//! Provides:
//! - [`EcclesiaMarkdownPlugin`]: `nsh_base::MarkdownPlugin` that tags fenced code blocks with
//!   their 1-based Markdown source line (enabling live two-way language updates) and routes GFM
//!   tables to the interactive table card while keeping native KaTeX math blocks intact.
//! - [`set_markdown_code_block_language`]: Pure CRLF-preserving rewriter that updates a fenced
//!   code block's opening info-string language tag in Markdown source.
//! - [`TableCopyFormat`] and [`format_table`]: Searchable table export/copy formats (`Markdown`,
//!   `CSV`, `TSV`, `HTML`, `LaTeX`, `Typst`, `JSON`).
//! - [`render_markdown_code_block_card`]: Rounded code card with a top toolbar (searchable
//!   597+ language `pygments-rs` dropdown, Wrap/Unwrap lines toggle, Copy button), tabular line
//!   numbers aligned to logical lines, and full `pygments-rs` syntax highlighting.
//! - [`render_markdown_table_card`]: Matching rounded table card with a searchable copy-format
//!   dropdown, Wrap/Unwrap lines toggle, Copy button, aligned columns, and inline formatting.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use ecclesia_editor::{
    PLAIN_TEXT_LANGUAGE, PygmentsLanguageInfo, highlight_code_lines, highlight_code_tokens,
    resolve_pygments_language, search_pygments_languages,
};
use ecclesia_search::{Base64Variant, base64_encode};
use ecclesia_ui::controls::{bar_tooltip, close_x_button};
use ecclesia_ui::icons::{Icon, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::text_view::{
    Block, CodeBlock, ColumnAlign, CustomNode, Document, Inline, ParseContext, Table, TableCell,
    mdast,
};
use nsh_base::{
    CodeHighlighter, EditorToken, MarkdownOptions, MarkdownPlugin, PopoverEvent, button, input,
    popover, text_view, theme,
};
use nsh_core::EllipsizeMode;
use nsh_core::element::{AdaptiveColor, BorderCurve, StyleRefinement};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Custom node name emitted by [`EcclesiaMarkdownPlugin`] for interactive GFM table cards.
pub(crate) const ECCLESIA_TABLE_NODE: &str = "ecclesia_table";

/// Row height (in logical points) for every option inside the searchable dropdown popover.
const PICKER_ROW_HEIGHT_PX: f32 = 32.0;
/// Maximum scrollable viewport height for the searchable dropdown list.
const PICKER_LIST_MAX_HEIGHT_PX: f32 = 276.0;
/// Fixed width of the searchable language/format dropdown popover.
const PICKER_POPOVER_WIDTH_PX: f32 = 252.0;
/// Code line height (in logical points) shared by wrapped and unwrapped code cards.
const CODE_LINE_HEIGHT_PX: f32 = 21.0;

/// Pure-vector monochrome wrap-lines SVG (`viewBox="0 0 24 24"`, `currentColor`).
const WRAP_LINES_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><line x1="3" y1="6" x2="21" y2="6"/><path d="M3 12h15a3 3 0 1 1 0 6h-4"/><polyline points="16 16 14 18 16 20"/><line x1="3" y1="18" x2="10" y2="18"/></svg>"#;

/// Pure-vector monochrome copy-to-clipboard SVG (`viewBox="0 0 24 24"`, `currentColor`).
const COPY_CLIPBOARD_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><rect width="13" height="13" x="9" y="9" rx="2" ry="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>"#;

fn encode_svg_data_uri(bytes: &[u8]) -> String {
    format!(
        "data:image/svg+xml;base64,{}",
        base64_encode(bytes, Base64Variant::Standard)
    )
}

fn wrap_lines_icon_view(
    size_px: f32,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    static URI: OnceLock<String> = OnceLock::new();
    let uri = URI.get_or_init(|| encode_svg_data_uri(WRAP_LINES_SVG));
    svg(uri.as_str())
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink(0.0)
        .text_color(tint)
}

fn copy_icon_view(
    size_px: f32,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
) -> impl IntoElement {
    static URI: OnceLock<String> = OnceLock::new();
    let uri = URI.get_or_init(|| encode_svg_data_uri(COPY_CLIPBOARD_SVG));
    svg(uri.as_str())
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink(0.0)
        .text_color(tint)
}

// =============================================================================
// Per-Pane Interactive Card Memory (preserves wrap / format across live edits)
// =============================================================================

/// Lightweight per-preview-pane memory keeping each code block's and table's wrap toggle and
/// selected table copy format stable while the user edits the Markdown source.
#[derive(Clone, Default)]
pub(crate) struct MarkdownCardMemory {
    code_wrap: Rc<RefCell<HashMap<String, bool>>>,
    table_wrap: Rc<RefCell<HashMap<String, bool>>>,
    table_format: Rc<RefCell<HashMap<String, TableCopyFormat>>>,
}

impl MarkdownCardMemory {
    fn code_wrap_for(&self, key: &str) -> bool {
        self.code_wrap.borrow().get(key).copied().unwrap_or(true)
    }

    fn set_code_wrap(&self, key: &str, wrap: bool) {
        self.code_wrap.borrow_mut().insert(key.to_owned(), wrap);
    }

    fn table_wrap_for(&self, key: &str) -> bool {
        self.table_wrap.borrow().get(key).copied().unwrap_or(true)
    }

    fn set_table_wrap(&self, key: &str, wrap: bool) {
        self.table_wrap.borrow_mut().insert(key.to_owned(), wrap);
    }

    fn table_format_for(&self, key: &str) -> TableCopyFormat {
        self.table_format
            .borrow()
            .get(key)
            .copied()
            .unwrap_or(TableCopyFormat::Markdown)
    }

    fn set_table_format(&self, key: &str, fmt: TableCopyFormat) {
        self.table_format.borrow_mut().insert(key.to_owned(), fmt);
    }
}

// =============================================================================
// Markdown Source Fence Language Rewriter
// =============================================================================

/// Updates the opening fenced code block language tag at 1-based `fence_start_line` inside
/// `source` to `new_alias`, preserving indentation, blockquote prefixes, fence length, trailing
/// metadata (such as `title="main.rs"`), and original `\r\n` vs `\n` line endings.
///
/// Passing `""`, `"text"`, `"plaintext"`, or `"plain"` removes the language tag so the fence
/// becomes plain text. If `fence_start_line` is out of bounds or not a fenced opening line
/// (```` ``` ```` or `~~~`), `source` is returned unchanged.
#[must_use]
pub fn set_markdown_code_block_language(
    source: &str,
    fence_start_line: usize,
    new_alias: &str,
) -> String {
    if source.is_empty() || fence_start_line == 0 {
        return source.to_owned();
    }
    let target_idx = fence_start_line - 1;
    let clean_alias = {
        let trimmed = new_alias.trim();
        if trimmed.is_empty()
            || matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "text" | "plaintext" | "plain" | "plain text" | "txt"
            )
        {
            ""
        } else {
            trimmed
        }
    };

    let mut out = String::with_capacity(source.len() + clean_alias.len() + 2);
    for (idx, segment) in source.split_inclusive('\n').enumerate() {
        if idx != target_idx {
            out.push_str(segment);
            continue;
        }
        let (line, eol) = if let Some(stripped) = segment.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = segment.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (segment, "")
        };

        if let Some(rewritten) = rewrite_opening_fence_line(line, clean_alias) {
            out.push_str(&rewritten);
            out.push_str(eol);
        } else {
            out.push_str(segment);
        }
    }

    out
}

fn rewrite_opening_fence_line(line: &str, new_alias: &str) -> Option<String> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'>') {
        i += 1;
    }
    if i >= bytes.len() || !matches!(bytes[i], b'`' | b'~') {
        return None;
    }
    let fence_byte = bytes[i];
    let fence_start = i;
    while i < bytes.len() && bytes[i] == fence_byte {
        i += 1;
    }
    if i - fence_start < 3 {
        return None;
    }

    let prefix = &line[..i];
    let after_fence = &line[i..];
    let rest_trimmed = after_fence.trim_start();
    // Extract trailing metadata after the first info word (if any).
    let trailing_meta = if rest_trimmed.is_empty() {
        ""
    } else if let Some(split_pos) = rest_trimmed.find(char::is_whitespace) {
        &rest_trimmed[split_pos..]
    } else {
        ""
    };

    let mut rebuilt = String::with_capacity(prefix.len() + new_alias.len() + trailing_meta.len());
    rebuilt.push_str(prefix);
    rebuilt.push_str(new_alias);
    if !new_alias.is_empty() || !trailing_meta.trim().is_empty() {
        rebuilt.push_str(trailing_meta);
    }
    Some(rebuilt)
}

// =============================================================================
// Markdown Table Formats & Serializers
// =============================================================================

/// Selectable format for copying or exporting a rendered Markdown table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TableCopyFormat {
    /// GitHub Flavored Markdown pipe table with column alignment markers.
    #[default]
    Markdown,
    /// Comma-Separated Values (RFC 4180 quoting).
    Csv,
    /// Tab-Separated Values (ideal for pasting directly into spreadsheets).
    Tsv,
    /// Semantic HTML `<table>` markup.
    Html,
    /// LaTeX `tabular` environment with column alignment specification.
    Latex,
    /// Typst `#table(...)` markup with column count and alignments.
    Typst,
    /// JSON array of objects keyed by column headers.
    Json,
}

impl TableCopyFormat {
    /// All selectable table formats in display order.
    pub const ALL: [Self; 7] = [
        Self::Markdown,
        Self::Csv,
        Self::Tsv,
        Self::Html,
        Self::Latex,
        Self::Typst,
        Self::Json,
    ];

    /// Stable machine identifier for picker selection.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Html => "html",
            Self::Latex => "latex",
            Self::Typst => "typst",
            Self::Json => "json",
        }
    }

    /// Human-readable display label shown in the table dropdown.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Html => "HTML",
            Self::Latex => "LaTeX",
            Self::Typst => "Typst",
            Self::Json => "JSON",
        }
    }

    /// Search aliases matched case-insensitively inside the table format dropdown.
    #[must_use]
    pub const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Markdown => &["markdown", "md", "gfm", "pipe"],
            Self::Csv => &["csv", "comma", "excel", "spreadsheet"],
            Self::Tsv => &["tsv", "tab", "sheets", "spreadsheet"],
            Self::Html => &["html", "htm", "table", "web"],
            Self::Latex => &["latex", "tex", "tabular"],
            Self::Typst => &["typst", "typ"],
            Self::Json => &["json", "data", "objects"],
        }
    }

    /// Parses a format identifier into a [`TableCopyFormat`].
    #[must_use]
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "markdown" | "md" => Some(Self::Markdown),
            "csv" => Some(Self::Csv),
            "tsv" => Some(Self::Tsv),
            "html" => Some(Self::Html),
            "latex" | "tex" => Some(Self::Latex),
            "typst" | "typ" => Some(Self::Typst),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

/// Filters [`TableCopyFormat::ALL`] by case-insensitive display label and alias match.
#[must_use]
pub fn search_table_formats(query: &str) -> Vec<TableCopyFormat> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return TableCopyFormat::ALL.to_vec();
    }
    let mut ranked: Vec<(u8, usize, TableCopyFormat)> = Vec::new();
    for (idx, fmt) in TableCopyFormat::ALL.into_iter().enumerate() {
        let label_lower = fmt.label().to_ascii_lowercase();
        let rank = if label_lower == needle
            || fmt
                .aliases()
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&needle))
        {
            Some(0)
        } else if label_lower.starts_with(&needle) {
            Some(1)
        } else if fmt
            .aliases()
            .iter()
            .any(|a| a.to_ascii_lowercase().starts_with(&needle))
        {
            Some(2)
        } else if label_lower.contains(&needle)
            || fmt
                .aliases()
                .iter()
                .any(|a| a.to_ascii_lowercase().contains(&needle))
        {
            Some(3)
        } else {
            None
        };
        if let Some(tier) = rank {
            ranked.push((tier, idx, fmt));
        }
    }
    ranked.sort_by_key(|&(tier, idx, _)| (tier, idx));
    ranked.into_iter().map(|(_, _, f)| f).collect()
}

/// Extracts plain text from an inline slice.
#[must_use]
pub(crate) fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    write_inlines_plain_text(inlines, &mut out);
    out
}

fn write_inlines_plain_text(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text { text } | Inline::Keyboard { text } => out.push_str(text),
            Inline::Code { code } => out.push_str(code),
            Inline::Math { tex } => out.push_str(tex),
            Inline::Strong { content }
            | Inline::Emphasis { content }
            | Inline::Strikethrough { content }
            | Inline::Underline { content }
            | Inline::Highlight { content, .. }
            | Inline::TextStyle { content, .. }
            | Inline::Superscript { content }
            | Inline::Subscript { content }
            | Inline::Small { content }
            | Inline::Link { content, .. } => write_inlines_plain_text(content, out),
            Inline::Image(img) => out.push_str(&img.alt),
            Inline::Break => out.push(' '),
            Inline::FootnoteReference { index, .. } => {
                out.push('[');
                out.push_str(&index.to_string());
                out.push(']');
            }
            Inline::Custom(node) => {
                if !node.content.is_empty() {
                    write_inlines_plain_text(&node.content, out);
                } else {
                    out.push_str(&node.text);
                }
            }
            _ => {}
        }
    }
}

/// Extracts inline Markdown syntax for faithful Markdown table round-trips.
fn inlines_to_markdown(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text { text } => out.push_str(text),
            Inline::Strong { content } => {
                out.push_str("**");
                out.push_str(&inlines_to_markdown(content));
                out.push_str("**");
            }
            Inline::Emphasis { content } => {
                out.push('*');
                out.push_str(&inlines_to_markdown(content));
                out.push('*');
            }
            Inline::Strikethrough { content } => {
                out.push_str("~~");
                out.push_str(&inlines_to_markdown(content));
                out.push_str("~~");
            }
            Inline::Code { code } => {
                out.push('`');
                out.push_str(code);
                out.push('`');
            }
            Inline::Math { tex } => {
                out.push('$');
                out.push_str(tex);
                out.push('$');
            }
            Inline::Link { url, content, .. } => {
                out.push('[');
                out.push_str(&inlines_to_markdown(content));
                out.push_str("](");
                out.push_str(url);
                out.push(')');
            }
            Inline::Image(img) => {
                out.push_str("![");
                out.push_str(&img.alt);
                out.push_str("](");
                out.push_str(&img.src);
                out.push(')');
            }
            Inline::Keyboard { text } => {
                out.push_str("<kbd>");
                out.push_str(text);
                out.push_str("</kbd>");
            }
            Inline::Underline { content } => {
                out.push_str("<u>");
                out.push_str(&inlines_to_markdown(content));
                out.push_str("</u>");
            }
            Inline::Highlight { content, .. } => {
                out.push_str("<mark>");
                out.push_str(&inlines_to_markdown(content));
                out.push_str("</mark>");
            }
            Inline::Superscript { content } => {
                out.push_str("<sup>");
                out.push_str(&inlines_to_markdown(content));
                out.push_str("</sup>");
            }
            Inline::Subscript { content } => {
                out.push_str("<sub>");
                out.push_str(&inlines_to_markdown(content));
                out.push_str("</sub>");
            }
            Inline::Small { content } | Inline::TextStyle { content, .. } => {
                out.push_str(&inlines_to_markdown(content));
            }
            Inline::Break => out.push_str("<br>"),
            Inline::FootnoteReference { label, .. } => {
                out.push_str("[^");
                out.push_str(label);
                out.push(']');
            }
            Inline::Custom(node) => out.push_str(&node.text),
            _ => {}
        }
    }
    out
}

/// Serializes `table` into the requested [`TableCopyFormat`].
#[must_use]
pub fn format_table(table: &Table, format: TableCopyFormat) -> String {
    let cols = table.columns();
    if cols == 0 {
        return String::new();
    }
    let cell_plain = |row: &[TableCell], col: usize| -> String {
        row.get(col)
            .map(|c| inlines_plain_text(&c.content))
            .unwrap_or_default()
    };
    let cell_md = |row: &[TableCell], col: usize| -> String {
        row.get(col)
            .map(|c| inlines_to_markdown(&c.content).replace('|', "\\|"))
            .unwrap_or_default()
    };

    match format {
        TableCopyFormat::Markdown => {
            let mut out = String::new();
            let head_cells: Vec<String> = if table.head.is_empty() {
                (0..cols).map(|i| format!("Column {}", i + 1)).collect()
            } else {
                (0..cols).map(|c| cell_md(&table.head, c)).collect()
            };
            out.push_str("| ");
            out.push_str(&head_cells.join(" | "));
            out.push_str(" |\n| ");
            let align_cells: Vec<&'static str> = (0..cols)
                .map(|c| match table.align.get(c).copied().unwrap_or_default() {
                    ColumnAlign::Left => ":---",
                    ColumnAlign::Center => ":---:",
                    ColumnAlign::Right => "---:",
                    ColumnAlign::None => "---",
                })
                .collect();
            out.push_str(&align_cells.join(" | "));
            out.push_str(" |");
            for row in &table.rows {
                out.push_str("\n| ");
                let cells: Vec<String> = (0..cols).map(|c| cell_md(row, c)).collect();
                out.push_str(&cells.join(" | "));
                out.push_str(" |");
            }
            out
        }
        TableCopyFormat::Csv => {
            let mut lines = Vec::new();
            if !table.head.is_empty() {
                lines.push(
                    (0..cols)
                        .map(|c| escape_csv_cell(&cell_plain(&table.head, c)))
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            for row in &table.rows {
                lines.push(
                    (0..cols)
                        .map(|c| escape_csv_cell(&cell_plain(row, c)))
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
            lines.join("\n")
        }
        TableCopyFormat::Tsv => {
            let sanitize = |s: String| s.replace(['\t', '\r', '\n'], " ");
            let mut lines = Vec::new();
            if !table.head.is_empty() {
                lines.push(
                    (0..cols)
                        .map(|c| sanitize(cell_plain(&table.head, c)))
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
            for row in &table.rows {
                lines.push(
                    (0..cols)
                        .map(|c| sanitize(cell_plain(row, c)))
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
            }
            lines.join("\n")
        }
        TableCopyFormat::Html => {
            let mut out = String::from("<table>\n");
            if !table.head.is_empty() {
                out.push_str("  <thead>\n    <tr>\n");
                for c in 0..cols {
                    let align_attr = html_align_attr(table.align.get(c).copied());
                    out.push_str("      <th");
                    out.push_str(align_attr);
                    out.push('>');
                    out.push_str(&escape_html(&cell_plain(&table.head, c)));
                    out.push_str("</th>\n");
                }
                out.push_str("    </tr>\n  </thead>\n");
            }
            out.push_str("  <tbody>\n");
            for row in &table.rows {
                out.push_str("    <tr>\n");
                for c in 0..cols {
                    let align_attr = html_align_attr(table.align.get(c).copied());
                    out.push_str("      <td");
                    out.push_str(align_attr);
                    out.push('>');
                    out.push_str(&escape_html(&cell_plain(row, c)));
                    out.push_str("</td>\n");
                }
                out.push_str("    </tr>\n");
            }
            out.push_str("  </tbody>\n</table>");
            out
        }
        TableCopyFormat::Latex => {
            let spec: String = (0..cols)
                .map(|c| match table.align.get(c).copied().unwrap_or_default() {
                    ColumnAlign::Center => 'c',
                    ColumnAlign::Right => 'r',
                    ColumnAlign::Left | ColumnAlign::None => 'l',
                })
                .collect();
            let mut out = format!("\\begin{{tabular}}{{{spec}}}\n\\hline\n");
            if !table.head.is_empty() {
                let cells: Vec<String> = (0..cols)
                    .map(|c| format!("\\textbf{{{}}}", escape_latex(&cell_plain(&table.head, c))))
                    .collect();
                out.push_str(&cells.join(" & "));
                out.push_str(" \\\\\n\\hline\n");
            }
            for row in &table.rows {
                let cells: Vec<String> = (0..cols)
                    .map(|c| escape_latex(&cell_plain(row, c)))
                    .collect();
                out.push_str(&cells.join(" & "));
                out.push_str(" \\\\\n");
            }
            out.push_str("\\hline\n\\end{tabular}");
            out
        }
        TableCopyFormat::Typst => {
            let align_spec: Vec<&'static str> = (0..cols)
                .map(|c| match table.align.get(c).copied().unwrap_or_default() {
                    ColumnAlign::Left => "left",
                    ColumnAlign::Center => "center",
                    ColumnAlign::Right => "right",
                    ColumnAlign::None => "auto",
                })
                .collect();
            let mut out = format!(
                "#table(\n  columns: {cols},\n  align: ({}),\n",
                align_spec.join(", ")
            );
            if !table.head.is_empty() {
                let cells: Vec<String> = (0..cols)
                    .map(|c| format!("[*{}*]", escape_typst(&cell_plain(&table.head, c))))
                    .collect();
                out.push_str("  table.header(");
                out.push_str(&cells.join(", "));
                out.push_str("),\n");
            }
            for row in &table.rows {
                let cells: Vec<String> = (0..cols)
                    .map(|c| format!("[{}]", escape_typst(&cell_plain(row, c))))
                    .collect();
                out.push_str("  ");
                out.push_str(&cells.join(", "));
                out.push_str(",\n");
            }
            out.push(')');
            out
        }
        TableCopyFormat::Json => {
            let keys: Vec<String> = (0..cols)
                .map(|c| {
                    let k = if table.head.is_empty() {
                        String::new()
                    } else {
                        cell_plain(&table.head, c).trim().to_owned()
                    };
                    if k.is_empty() {
                        format!("column_{}", c + 1)
                    } else {
                        k
                    }
                })
                .collect();
            let objects: Vec<serde_json::Value> = table
                .rows
                .iter()
                .map(|row| {
                    let mut map = serde_json::Map::with_capacity(cols);
                    for (c, key) in keys.iter().enumerate() {
                        map.insert(key.clone(), serde_json::Value::String(cell_plain(row, c)));
                    }
                    serde_json::Value::Object(map)
                })
                .collect();
            serde_json::to_string_pretty(&objects).unwrap_or_else(|_| "[]".to_owned())
        }
    }
}

fn escape_csv_cell(raw: &str) -> String {
    if raw.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_owned()
    }
}

fn html_align_attr(align: Option<ColumnAlign>) -> &'static str {
    match align.unwrap_or_default() {
        ColumnAlign::Left => " align=\"left\"",
        ColumnAlign::Center => " align=\"center\"",
        ColumnAlign::Right => " align=\"right\"",
        ColumnAlign::None => "",
    }
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn escape_latex(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '$' => out.push_str("\\$"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            other => out.push(other),
        }
    }
    out
}

fn escape_typst(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '#' | '$' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '@' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

// =============================================================================
// MarkdownPlugin: Tag Code Blocks with Source Line + Route Tables to Cards
// =============================================================================

/// NSH [`MarkdownPlugin`] powering Ecclesia Editor's interactive code block and table cards.
///
/// - Leaves ` ```math ` fences untouched so `TextView` renders native KaTeX display formulas.
/// - Tags every other `mdast::Node::Code` with its 1-based source line in `CodeBlock.id` so
///   selecting a language in the preview card updates the Markdown fence directly.
/// - Converts every `mdast::Node::Table` into an [`ECCLESIA_TABLE_NODE`] [`CustomNode`] carrying
///   the parsed [`Table`] JSON payload and plain-text copy fallback.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct EcclesiaMarkdownPlugin;

impl MarkdownPlugin for EcclesiaMarkdownPlugin {
    fn name(&self) -> &str {
        "ecclesia-interactive-markdown-blocks"
    }

    fn block(&self, node: &mdast::Node, cx: &mut ParseContext<'_>) -> Option<Block> {
        match node {
            mdast::Node::Code(code) => {
                if code
                    .lang
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case("math"))
                {
                    return None;
                }
                let mut block = CodeBlock::new(code.lang.clone(), code.value.clone());
                block.id = node.position().map(|p| p.start.line.to_string());
                block.meta = code.meta.clone();
                Some(Block::CodeBlock(block))
            }
            mdast::Node::Table(table) => {
                let mut rows_iter = table.children.iter().filter_map(|row| match row {
                    mdast::Node::TableRow(r) => Some(r),
                    _ => None,
                });
                let read_row =
                    |row: &mdast::TableRow, cx: &mut ParseContext<'_>| -> Vec<TableCell> {
                        row.children
                            .iter()
                            .map(|cell| {
                                let inlines = cell
                                    .children()
                                    .map(|children| cx.inlines(children))
                                    .unwrap_or_default();
                                TableCell::new(inlines)
                            })
                            .collect()
                    };
                let head = rows_iter
                    .next()
                    .map(|r| read_row(r, cx))
                    .unwrap_or_default();
                let width = head.len();
                let body_rows: Vec<Vec<TableCell>> = rows_iter
                    .map(|row| {
                        let mut cells = read_row(row, cx);
                        cells.resize_with(width, TableCell::default);
                        cells
                    })
                    .collect();

                let mut parsed = Table::default();
                parsed.align = table
                    .align
                    .iter()
                    .map(|a| match a {
                        mdast::AlignKind::Left => ColumnAlign::Left,
                        mdast::AlignKind::Center => ColumnAlign::Center,
                        mdast::AlignKind::Right => ColumnAlign::Right,
                        mdast::AlignKind::None => ColumnAlign::None,
                    })
                    .collect();
                parsed.head = head;
                parsed.rows = body_rows;

                let plain = format_table(&parsed, TableCopyFormat::Tsv);
                let data = serde_json::to_value(&parsed).unwrap_or(serde_json::Value::Null);
                let mut custom = CustomNode::new(ECCLESIA_TABLE_NODE)
                    .with_data(data)
                    .with_text(plain);
                if let Some(pos) = node.position() {
                    custom = custom.with_attribute("line", pos.start.line.to_string());
                }
                Some(Block::Custom(custom))
            }
            _ => None,
        }
    }
}

// =============================================================================
// Pygments Syntax Colors (Adaptive Light & Dark + Fallback CodeHighlighter)
// =============================================================================

/// Maps a semantic [`EditorToken`] to a high-contrast Light/Dark adaptive foreground color.
#[must_use]
pub(crate) fn pygments_token_color(token: EditorToken) -> AdaptiveColor {
    match token {
        EditorToken::Comment => AdaptiveColor::rgb(0x007a00, 0x7a9f65),
        EditorToken::Keyword => AdaptiveColor::rgb(0x9b00c4, 0xc792ea),
        EditorToken::Title => AdaptiveColor::rgb(0x0b4f9c, 0x82aaff),
        EditorToken::Built => AdaptiveColor::rgb(0x1b7285, 0x4ec9b0),
        EditorToken::String => AdaptiveColor::rgb(0x0a7b50, 0xc3e88d),
        EditorToken::Number => AdaptiveColor::rgb(0xb45309, 0xf78c6c),
        EditorToken::Attr => AdaptiveColor::rgb(0xb91c1c, 0xffcb6b),
        EditorToken::Deletion => AdaptiveColor::rgb(0xb91c1c, 0xf87171),
    }
}

/// Maps a semantic [`EditorToken`] to an NSH [`StyleRefinement`] for [`CodeHighlighter`].
#[must_use]
fn pygments_token_style(token: EditorToken) -> StyleRefinement {
    let base = StyleRefinement::default().text_color(pygments_token_color(token));
    match token {
        EditorToken::Comment => base.italic(),
        _ => base,
    }
}

/// Builds a `pygments-rs` [`CodeHighlighter`] context for `TextView` so every Markdown code block
/// (including any fallback or nested block) highlights through Pygments.
#[must_use]
pub(crate) fn build_markdown_pygments_highlighter() -> CodeHighlighter {
    CodeHighlighter::new(|code: &CodeBlock| {
        let lang = code
            .language
            .as_deref()
            .map(str::trim)
            .unwrap_or(PLAIN_TEXT_LANGUAGE.alias);
        highlight_code_tokens(lang, &code.code)
            .into_iter()
            .map(|(range, tok)| (range, pygments_token_style(tok)))
            .collect()
    })
}

// =============================================================================
// Shared Searchable Dropdown Popover + Header Toolbar Primitives
// =============================================================================

/// One selectable option rendered inside [`searchable_picker_popover`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct PickerOption {
    id: SharedString,
    label: SharedString,
}

fn header_vertical_divider() -> impl IntoElement {
    view()
        .w(px(1.0))
        .h(px(14.0))
        .mx(px(4.0))
        .flex_shrink(0.0)
        .bg(move || theme().border)
}

/// Static labels and test identifiers for [`searchable_picker_popover`].
#[derive(Debug, Clone, Copy)]
struct PickerConfig {
    trigger_test_id: &'static str,
    search_test_id: &'static str,
    a11y_label: &'static str,
    search_placeholder: &'static str,
    empty_label: &'static str,
}

/// Anchored searchable dropdown popover matching the reference screenshot:
/// compact header trigger (`Label v`) opening an elevated popover with a leading magnifying-glass
/// `Search` input box and a virtualized scrollable list with keyboard navigation.
fn searchable_picker_popover(
    cfg: PickerConfig,
    selected_id: impl Fn() -> SharedString + Copy + 'static,
    selected_label: impl Fn() -> SharedString + Copy + 'static,
    search_options: impl Fn(&str) -> Vec<PickerOption> + Copy + 'static,
    on_select: impl Fn(SharedString) + 'static,
) -> impl IntoElement {
    let on_select: Rc<dyn Fn(SharedString)> = Rc::new(on_select);
    let open = signal(false);
    let query = signal(String::new());
    let highlight_idx = signal(0_usize);
    let filtered = computed(move || {
        let q = query.get();
        search_options(&q)
    });

    // Reset query and scroll highlight cleanly whenever the popover opens or closes.
    effect(move || {
        let is_open = open.get();
        untracked(|| {
            if is_open {
                query.set(String::new());
                let cur = selected_id();
                let pos = filtered
                    .with_untracked(|opts| opts.iter().position(|o| o.id == cur))
                    .unwrap_or(0);
                highlight_idx.set(pos);
            } else {
                query.set(String::new());
            }
        });
    });

    // Keep highlight index within bounds as the search query narrows results.
    effect(move || {
        let len = filtered.with(Vec::len);
        let cur = highlight_idx.get_untracked();
        if len == 0 || cur >= len {
            untracked(|| highlight_idx.set(0));
        }
    });

    // Keyboard navigation while the popover is open (`Up`, `Down`, `Enter`).
    {
        let on_select_enter = Rc::clone(&on_select);
        effect(move || {
            if !open.get() {
                return;
            }
            let nav_opts = KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                repeat: true,
                pass_through: false,
                for_focus: false,
                over_focused: OverFocused::Always,
            };
            on_key_with("down", nav_opts, move |_| {
                let len = filtered.with_untracked(Vec::len);
                if len > 0 {
                    highlight_idx.update(|i| *i = (*i + 1) % len);
                }
            });
            on_key_with("up", nav_opts, move |_| {
                let len = filtered.with_untracked(Vec::len);
                if len > 0 {
                    highlight_idx.update(|i| *i = if *i == 0 { len - 1 } else { *i - 1 });
                }
            });
            let enter_opts = KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                repeat: false,
                pass_through: false,
                for_focus: false,
                over_focused: OverFocused::Always,
            };
            let on_select_key = Rc::clone(&on_select_enter);
            on_key_with("enter", enter_opts, move |_| {
                let picked = filtered.with_untracked(|opts| {
                    opts.get(highlight_idx.get_untracked())
                        .map(|o| o.id.clone())
                });
                if let Some(id) = picked {
                    on_select_key(id);
                    open.set(false);
                }
            });
        });
    }

    let trigger = view()
        .test_id(cfg.trigger_test_id)
        .role(AccessibilityRole::Combobox)
        .label(cfg.a11y_label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(px(26.0))
        .px(px(8.0))
        .max_w(px(184.0))
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || {
            if open.get() {
                theme().accent
            } else {
                theme().background.opacity(0.0)
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.bg(move || theme().foreground.opacity(0.12)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(selected_label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if open.get() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                })
                .number_of_lines(1u32)
                .text_overflow(EllipsizeMode::Tail),
        )
        .child(icon_view_tinted(Icon::ChevronDown, 13.0, move || {
            if open.get() {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        }));

    popover()
        .open(move || Some(open.get()))
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(6.0))
        .margin(px(8.0))
        .close_on_escape(true)
        .close_on_press_outside(true)
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _reason) = ev {
                open.set(*next);
            }
        })
        .trigger(trigger)
        .child(
            view()
                .w(px(PICKER_POPOVER_WIDTH_PX))
                .flex_col()
                .p(px(6.0))
                .gap(px(4.0))
                .rounded(px(10.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                // Search field with leading magnifying glass icon
                .child(
                    view()
                        .w_full()
                        .h(px(34.0))
                        .px(px(10.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(8.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().background)
                        .border(px(1.5))
                        .border_color(move || theme().border)
                        .focus_within(|s| s.border_color(move || theme().ring))
                        .child(icon_view_tinted(Icon::Search, 14.0, move || {
                            theme().muted_foreground
                        }))
                        .child(
                            input()
                                .test_id(cfg.search_test_id)
                                .flex_1()
                                .min_w(px(0.0))
                                .value(move || query.get())
                                .placeholder(cfg.search_placeholder)
                                .label(cfg.search_placeholder)
                                .auto_correct(false)
                                .auto_focus(true)
                                .on_change(move |next: &str| {
                                    query.set(next.to_owned());
                                    highlight_idx.set(0);
                                })
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground)
                                .placeholder_color(move || color(theme().muted_foreground))
                                .caret_color(move || color(theme().foreground)),
                        )
                        .child(when(
                            move || query.with(|q| !q.is_empty()),
                            move || {
                                close_x_button("Clear search", 18.0, 10.0, 9.0, move || {
                                    query.set(String::new());
                                    highlight_idx.set(0);
                                })
                            },
                        )),
                )
                // Virtualized scrollable options list
                .child(when(
                    move || filtered.with(|opts| !opts.is_empty()),
                    move || {
                        let on_select_list = Rc::clone(&on_select);
                        scroll()
                            .role(AccessibilityRole::Listbox)
                            .smooth_wheel(true)
                            .max_h(px(PICKER_LIST_MAX_HEIGHT_PX))
                            .fading_edge_length(move || nsh_core::FadingEdge::both(px(8.0)))
                            .child(
                                list(
                                    move || filtered.with(Vec::len),
                                    move |at: Position| {
                                        let on_select_row = Rc::clone(&on_select_list);
                                        let is_selected = move || {
                                            let cur = selected_id();
                                            filtered.with(|opts| {
                                                opts.get(at.index()).is_some_and(|o| o.id == cur)
                                            })
                                        };
                                        let is_lit = move || highlight_idx.get() == at.index();
                                        let row_label = move || {
                                            filtered.with(|opts| {
                                                opts.get(at.index())
                                                    .map(|o| o.label.clone())
                                                    .unwrap_or_default()
                                            })
                                        };
                                        button()
                                            .role(Some(AccessibilityRole::Option))
                                            .accessibility_label(move || Some(row_label()))
                                            .selected(is_selected)
                                            .cursor(Cursor::Pointer)
                                            .w_full()
                                            .h(px(PICKER_ROW_HEIGHT_PX))
                                            .px(px(10.0))
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .rounded(px(6.0))
                                            .border_curve(BorderCurve::Continuous)
                                            .bg(move || {
                                                if is_lit() {
                                                    theme().accent
                                                } else if is_selected() {
                                                    theme().primary.opacity(0.10)
                                                } else {
                                                    theme().popover.opacity(0.0)
                                                }
                                            })
                                            .hover(|s| s.bg(move || theme().accent))
                                            .active(|s| {
                                                s.bg(move || theme().foreground.opacity(0.12))
                                            })
                                            .on_mouse_enter(move |_: &MouseEvent| {
                                                highlight_idx.set(at.index());
                                            })
                                            .on_press(move || {
                                                let picked = filtered.with_untracked(|opts| {
                                                    opts.get(at.index()).map(|o| o.id.clone())
                                                });
                                                if let Some(id) = picked {
                                                    on_select_row(id);
                                                    open.set(false);
                                                }
                                            })
                                            .child(
                                                text(row_label)
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_size(px(13.0))
                                                    .style_when(is_selected, |s| {
                                                        s.font_weight(FontWeight::SEMIBOLD)
                                                    })
                                                    .text_color(move || theme().popover_foreground)
                                                    .number_of_lines(1u32)
                                                    .text_overflow(EllipsizeMode::Tail),
                                            )
                                            .child(when(is_selected, move || {
                                                icon_view_tinted(Icon::Check, 13.0, move || {
                                                    theme().primary
                                                })
                                            }))
                                    },
                                )
                                .key_at(move |idx| {
                                    filtered.with(|opts| {
                                        opts.get(idx).map(|o| o.id.clone()).unwrap_or_default()
                                    })
                                })
                                .viewport(ListViewport::Parent)
                                .estimated_item_size(px(PICKER_ROW_HEIGHT_PX)),
                            )
                    },
                ))
                // Empty search fallback
                .child(when(
                    move || filtered.with(Vec::is_empty),
                    move || {
                        view()
                            .w_full()
                            .py(px(14.0))
                            .px(px(10.0))
                            .items_center()
                            .justify_center()
                            .child(
                                text(cfg.empty_label)
                                    .text_size(px(12.5))
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                )),
        )
}

// =============================================================================
// Interactive Code Block Card (Pygments Highlighting + Wrap/Unwrap + Copy)
// =============================================================================

/// Renders a single logical line of code highlighted with `pygments-rs` semantic tokens.
fn render_highlighted_code_line(
    line: &str,
    tokens: &[(Range<usize>, EditorToken)],
    nowrap: bool,
) -> AnyElement {
    let base = if line.is_empty() {
        text(" ")
    } else if tokens.is_empty() {
        text(line.to_owned())
    } else {
        let mut spans: Vec<AnyElement> = Vec::with_capacity(tokens.len() * 2 + 1);
        let mut at = 0usize;
        for (range, tok) in tokens {
            if range.start < at
                || range.end <= range.start
                || range.end > line.len()
                || !line.is_char_boundary(range.start)
                || !line.is_char_boundary(range.end)
            {
                continue;
            }
            if range.start > at {
                spans.push(text(line[at..range.start].to_owned()).into_element());
            }
            let mut span =
                text(line[range.clone()].to_owned()).text_color(pygments_token_color(*tok));
            if matches!(tok, EditorToken::Comment) {
                span = span.italic();
            }
            spans.push(span.into_element());
            at = range.end;
        }
        if at < line.len() {
            spans.push(text(line[at..].to_owned()).into_element());
        }
        text("").children(spans)
    };

    let styled = base
        .font_family(DEFAULT_CODE_FONT_STACK)
        .writing_direction(WritingDirection::Ltr)
        .text_size(px(13.0))
        .line_height(px(CODE_LINE_HEIGHT_PX))
        .text_color(move || theme().foreground)
        .select_text();

    if nowrap {
        styled.number_of_lines(1u32).into_element()
    } else {
        styled.into_element()
    }
}

/// Renders an interactive Markdown fenced code block card with:
/// - Rounded elevated card surface adapting cleanly to Light, Dark, and High-Contrast themes.
/// - Top header bar: `"Code block"` on the left; searchable 597+ language Pygments dropdown,
///   Wrap/Unwrap lines toggle, and Copy button with checkmark confirmation on the right.
/// - Tabular-num line-number gutter aligned to logical lines (and pinned on the left when
///   horizontally scrolling unwrapped code).
/// - Full `pygments-rs` syntax highlighting that updates instantaneously when switching languages.
pub(crate) fn render_markdown_code_block_card(
    code: &CodeBlock,
    memory: MarkdownCardMemory,
    on_change_code_language: impl Fn(usize, String) + Copy + 'static,
) -> AnyElement {
    let source_line = code.id.as_deref().and_then(|s| s.parse::<usize>().ok());
    let card_key = code
        .id
        .clone()
        .unwrap_or_else(|| format!("code:{}", code.code.len()));
    let initial_lang: &'static PygmentsLanguageInfo =
        resolve_pygments_language(code.language.as_deref().unwrap_or(""));

    let selected_alias = signal(SharedString::from(initial_lang.alias));
    let wrap_lines = signal(memory.code_wrap_for(&card_key));
    let copied = signal(false);
    let copy_seq = signal(0_u64);

    let raw_code = Rc::new(code.code.clone());
    let lines: Rc<Vec<String>> = Rc::new(
        code.code
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .collect(),
    );
    let line_count = lines.len().max(1);
    let gutter_digits = line_count.to_string().len();
    let gutter_w = (gutter_digits as f32 * 8.5 + 18.0).max(36.0);

    let raw_code_hl = Rc::clone(&raw_code);
    let highlighted_lines = computed(move || {
        let alias = selected_alias.get();
        Rc::new(highlight_code_lines(alias.as_str(), &raw_code_hl))
    });

    let selected_label = move || {
        let alias = selected_alias.get();
        SharedString::from(resolve_pygments_language(alias.as_str()).name)
    };

    let search_langs = |q: &str| -> Vec<PickerOption> {
        search_pygments_languages(q)
            .into_iter()
            .map(|lang| PickerOption {
                id: SharedString::from(lang.alias),
                label: SharedString::from(lang.name),
            })
            .collect()
    };

    let lang_picker = searchable_picker_popover(
        PickerConfig {
            trigger_test_id: "md-code-lang-trigger",
            search_test_id: "md-code-lang-search",
            a11y_label: "Select code block language",
            search_placeholder: "Search",
            empty_label: "No matching languages",
        },
        move || selected_alias.get(),
        selected_label,
        search_langs,
        move |next_alias| {
            selected_alias.set(next_alias.clone());
            if let Some(line) = source_line {
                on_change_code_language(line, next_alias.to_string());
            }
        },
    );

    let wrap_btn = {
        let toggle_wrap = move || {
            let next = !wrap_lines.get_untracked();
            wrap_lines.set(next);
            memory.set_code_wrap(&card_key, next);
        };
        button()
            .test_id("md-code-wrap-btn")
            .accessibility_label(move || {
                Some(SharedString::from(if wrap_lines.get() {
                    "Unwrap lines"
                } else {
                    "Wrap lines"
                }))
            })
            .tooltip(bar_tooltip("Toggle line wrapping in this code block"))
            .on_press(toggle_wrap)
            .cursor(Cursor::Pointer)
            .h(px(26.0))
            .px(px(8.0))
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_curve(BorderCurve::Continuous)
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.bg(move || theme().foreground.opacity(0.12)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(wrap_lines_icon_view(14.0, move || {
                if !wrap_lines.get() {
                    theme().primary
                } else {
                    theme().muted_foreground
                }
            }))
            .child(
                text(move || {
                    SharedString::from(if wrap_lines.get() {
                        "Unwrap lines"
                    } else {
                        "Wrap lines"
                    })
                })
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground)
                .number_of_lines(1u32),
            )
    };

    let copy_btn = {
        let raw_code_copy = Rc::clone(&raw_code);
        button()
            .test_id("md-code-copy-btn")
            .accessibility_label("Copy code block")
            .tooltip(bar_tooltip("Copy code to clipboard"))
            .on_press(move || {
                drop(set_clipboard_text(raw_code_copy.as_str().to_owned()));
                let seq = copy_seq.get_untracked().wrapping_add(1);
                copy_seq.set(seq);
                copied.set(true);
                spawn(async move {
                    timer(Duration::from_millis(1600)).await;
                    if copy_seq.get_untracked() == seq {
                        copied.set(false);
                    }
                });
            })
            .cursor(Cursor::Pointer)
            .h(px(26.0))
            .px(px(8.0))
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_curve(BorderCurve::Continuous)
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.bg(move || theme().foreground.opacity(0.12)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(dynamic(move || {
                if copied.get() {
                    icon_view_tinted(Icon::Check, 14.0, move || theme().primary).into_element()
                } else {
                    copy_icon_view(14.0, move || theme().muted_foreground).into_element()
                }
            }))
            .child(
                text(move || SharedString::from(if copied.get() { "Copied" } else { "Copy" }))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if copied.get() {
                            theme().primary
                        } else {
                            theme().muted_foreground
                        }
                    })
                    .number_of_lines(1u32),
            )
    };

    let header = view()
        .w_full()
        .min_h(px(38.0))
        .px(px(14.0))
        .py(px(6.0))
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .bg(move || theme().muted.opacity(0.45))
        .border_b_1()
        .border_color(move || theme().border.opacity(0.75))
        .child(
            text("Code block")
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground)
                .number_of_lines(1u32),
        )
        .child(view().flex_1().min_w(px(8.0)))
        .child(lang_picker)
        .child(header_vertical_divider())
        .child(wrap_btn)
        .child(header_vertical_divider())
        .child(copy_btn);

    let lines_body = Rc::clone(&lines);
    let body = dynamic(move || {
        let is_wrapped = wrap_lines.get();
        let hl = highlighted_lines.get();
        if is_wrapped {
            // Wrapped layout: each logical line is a row with its line number pinned at the top.
            let rows: Vec<AnyElement> = lines_body
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    let spans = hl.get(i).map_or(&[][..], Vec::as_slice);
                    view()
                        .w_full()
                        .flex_row()
                        .items_start()
                        .child(
                            view()
                                .w(px(gutter_w))
                                .pr(px(14.0))
                                .flex_shrink(0.0)
                                .items_end()
                                .pointer_events(PointerEvents::None)
                                .child(
                                    text((i + 1).to_string())
                                        .tabular_nums()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .text_size(px(12.5))
                                        .line_height(px(CODE_LINE_HEIGHT_PX))
                                        .text_color(move || theme().muted_foreground.opacity(0.62)),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(render_highlighted_code_line(line, spans, false)),
                        )
                        .into_element()
                })
                .collect();

            view()
                .w_full()
                .flex_col()
                .py(px(12.0))
                .pr(px(16.0))
                .children(rows)
                .into_element()
        } else {
            // Unwrapped layout: fixed left line-number gutter + horizontally scrollable single-line rows.
            let gutter_rows: Vec<AnyElement> = (0..lines_body.len())
                .map(|i| {
                    view()
                        .h(px(CODE_LINE_HEIGHT_PX))
                        .w_full()
                        .items_end()
                        .justify_center()
                        .child(
                            text((i + 1).to_string())
                                .tabular_nums()
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .text_size(px(12.5))
                                .line_height(px(CODE_LINE_HEIGHT_PX))
                                .text_color(move || theme().muted_foreground.opacity(0.62)),
                        )
                        .into_element()
                })
                .collect();

            let code_rows: Vec<AnyElement> = lines_body
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    let spans = hl.get(i).map_or(&[][..], Vec::as_slice);
                    view()
                        .h(px(CODE_LINE_HEIGHT_PX))
                        .flex_row()
                        .items_center()
                        .child(render_highlighted_code_line(line, spans, true))
                        .into_element()
                })
                .collect();

            view()
                .w_full()
                .flex_row()
                .items_start()
                .child(
                    view()
                        .w(px(gutter_w))
                        .py(px(12.0))
                        .pr(px(14.0))
                        .flex_col()
                        .flex_shrink(0.0)
                        .border_r_1()
                        .border_color(move || theme().border.opacity(0.5))
                        .pointer_events(PointerEvents::None)
                        .children(gutter_rows),
                )
                .child(
                    scroll().horizontal().flex_1().min_w(px(0.0)).child(
                        view()
                            .flex_col()
                            .py(px(12.0))
                            .px(px(14.0))
                            .children(code_rows),
                    ),
                )
                .into_element()
        }
    });

    view()
        .test_id("md-code-card")
        .w_full()
        .flex_col()
        .direction(LayoutDirection::Ltr)
        .overflow_hidden()
        .rounded(px(10.0))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .child(header)
        .child(body)
        .into_element()
}

// =============================================================================
// Interactive Markdown Table Card (Searchable Format + Wrap/Unwrap + Copy)
// =============================================================================

fn cell_needs_rich_text_view(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Math { .. } | Inline::Image(_) => true,
        Inline::Strong { content }
        | Inline::Emphasis { content }
        | Inline::Strikethrough { content }
        | Inline::Underline { content }
        | Inline::Highlight { content, .. }
        | Inline::TextStyle { content, .. }
        | Inline::Superscript { content }
        | Inline::Subscript { content }
        | Inline::Small { content }
        | Inline::Link { content, .. } => cell_needs_rich_text_view(content),
        _ => false,
    })
}

fn render_inline_span(inline: &Inline, nowrap: bool) -> AnyElement {
    match inline {
        Inline::Text { text: t } => text(t.clone()).into_element(),
        Inline::Strong { content } => text("")
            .font_weight(FontWeight::SEMIBOLD)
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Emphasis { content } => text("")
            .italic()
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Strikethrough { content } => text("")
            .line_through()
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Underline { content } => text("")
            .underline()
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Highlight { content, .. } => text("")
            .font_weight(FontWeight::MEDIUM)
            .text_color(move || theme().primary)
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Code { code } => text(code.clone())
            .font_family(DEFAULT_CODE_FONT_STACK)
            .text_size(px(12.5))
            .text_color(move || theme().primary)
            .into_element(),
        Inline::Keyboard { text: k } => text(k.clone())
            .font_family(DEFAULT_CODE_FONT_STACK)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(12.0))
            .into_element(),
        Inline::Link { content, .. } => text("")
            .underline()
            .text_color(move || theme().primary)
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Superscript { content } => text("")
            .text_size(px(11.0))
            .align_super()
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Subscript { content } => text("")
            .text_size(px(11.0))
            .align_sub()
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Small { content } => text("")
            .text_size(px(11.5))
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::TextStyle { content, .. } => text("")
            .children(content.iter().map(|c| render_inline_span(c, nowrap)))
            .into_element(),
        Inline::Break => text(if nowrap { " " } else { "\n" }).into_element(),
        Inline::FootnoteReference { index, .. } => text(format!("[{index}]"))
            .text_size(px(11.0))
            .text_color(move || theme().primary)
            .into_element(),
        Inline::Math { tex } => text(tex.clone())
            .font_family(DEFAULT_CODE_FONT_STACK)
            .into_element(),
        Inline::Image(img) => text(img.alt.clone()).into_element(),
        Inline::Custom(node) => text(node.text.clone()).into_element(),
        _ => text("").into_element(),
    }
}

fn render_table_cell_content(
    inlines: &[Inline],
    align: ColumnAlign,
    is_header: bool,
    nowrap: bool,
) -> AnyElement {
    if !nowrap && cell_needs_rich_text_view(inlines) {
        let doc = Document::new(vec![Block::paragraph(inlines.to_vec())]);
        return view()
            .w_full()
            .min_w(px(0.0))
            .child(
                text_view()
                    .document(Some(doc))
                    .options(MarkdownOptions::default())
                    .selectable(true),
            )
            .into_element();
    }

    let base = if inlines.is_empty() {
        text(" ")
    } else {
        text("").children(inlines.iter().map(|i| render_inline_span(i, nowrap)))
    };

    let aligned = match align {
        ColumnAlign::Center => base.text_center(),
        ColumnAlign::Right => base.text_right(),
        ColumnAlign::Left | ColumnAlign::None => base.text_left(),
    };

    let styled = aligned
        .text_size(px(if is_header { 12.5 } else { 13.0 }))
        .line_height(px(20.0))
        .when(is_header, |t| t.font_weight(FontWeight::SEMIBOLD))
        .text_color(move || theme().foreground)
        .select_text();

    if nowrap {
        styled.number_of_lines(1u32).into_element()
    } else {
        styled.into_element()
    }
}

/// Computes per-column proportional weights (for wrapped layout) and unwrapped widths in points.
fn compute_table_column_metrics(table: &Table) -> (Vec<f32>, Vec<f32>) {
    let cols = table.columns().max(1);
    let mut max_chars = vec![4usize; cols];

    let mut scan_row = |row: &[TableCell]| {
        let mut c = 0usize;
        for cell in row {
            if c >= cols {
                break;
            }
            let span = cell.span().min(cols - c);
            if span == 1 {
                let len = inlines_plain_text(&cell.content).chars().count();
                max_chars[c] = max_chars[c].max(len);
            }
            c += span;
        }
    };

    if !table.head.is_empty() {
        scan_row(&table.head);
    }
    for row in &table.rows {
        scan_row(row);
    }

    let weights: Vec<f32> = max_chars.iter().map(|&n| (n.clamp(6, 48)) as f32).collect();
    let nowrap_px: Vec<f32> = max_chars
        .iter()
        .map(|&n| (n as f32 * 8.2 + 28.0).clamp(84.0, 560.0))
        .collect();
    (weights, nowrap_px)
}

/// Renders an interactive Markdown GFM table card matching the code block card's design:
/// - Rounded card container with top header bar (`"Table"` + dimensions on the left; searchable
///   copy-format dropdown, Wrap/Unwrap lines toggle, and Copy button on the right).
/// - Wrapped mode fits proportional columns inside the card with multi-line cell wrapping;
///   Unwrapped mode renders crisp single-line cells inside a smooth horizontal scroll container.
pub(crate) fn render_markdown_table_card(
    node: &CustomNode,
    memory: MarkdownCardMemory,
) -> AnyElement {
    let Ok(table) = serde_json::from_value::<Table>(node.data.clone()) else {
        return view()
            .w_full()
            .p(px(12.0))
            .child(text(node.text.clone()).select_text())
            .into_element();
    };

    let card_key = node
        .attributes
        .get("line")
        .map(|l| format!("table:{l}"))
        .unwrap_or_else(|| format!("table:{}x{}", table.rows.len(), table.columns()));

    let cols = table.columns().max(1);
    let data_rows = table.rows.len();
    let dims_label = format!("{data_rows} x {cols}");

    let selected_format = signal(memory.table_format_for(&card_key));
    let wrap_lines = signal(memory.table_wrap_for(&card_key));
    let copied = signal(false);
    let copy_seq = signal(0_u64);

    let table_rc = Rc::new(table);
    let card_key_rc = Rc::new(card_key);

    let format_picker = {
        let memory = memory.clone();
        let card_key_fmt = Rc::clone(&card_key_rc);
        searchable_picker_popover(
            PickerConfig {
                trigger_test_id: "md-table-format-trigger",
                search_test_id: "md-table-format-search",
                a11y_label: "Select table copy format",
                search_placeholder: "Search",
                empty_label: "No matching formats",
            },
            move || SharedString::from(selected_format.get().id()),
            move || SharedString::from(selected_format.get().label()),
            |q| {
                search_table_formats(q)
                    .into_iter()
                    .map(|f| PickerOption {
                        id: SharedString::from(f.id()),
                        label: SharedString::from(f.label()),
                    })
                    .collect()
            },
            move |next_id| {
                if let Some(fmt) = TableCopyFormat::from_id(next_id.as_str()) {
                    selected_format.set(fmt);
                    memory.set_table_format(&card_key_fmt, fmt);
                }
            },
        )
    };

    let wrap_btn = {
        let card_key_wrap = card_key_rc;
        button()
            .test_id("md-table-wrap-btn")
            .accessibility_label(move || {
                Some(SharedString::from(if wrap_lines.get() {
                    "Unwrap lines"
                } else {
                    "Wrap lines"
                }))
            })
            .tooltip(bar_tooltip("Toggle cell text wrapping in this table"))
            .on_press(move || {
                let next = !wrap_lines.get_untracked();
                wrap_lines.set(next);
                memory.set_table_wrap(&card_key_wrap, next);
            })
            .cursor(Cursor::Pointer)
            .h(px(26.0))
            .px(px(8.0))
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_curve(BorderCurve::Continuous)
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.bg(move || theme().foreground.opacity(0.12)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(wrap_lines_icon_view(14.0, move || {
                if !wrap_lines.get() {
                    theme().primary
                } else {
                    theme().muted_foreground
                }
            }))
            .child(
                text(move || {
                    SharedString::from(if wrap_lines.get() {
                        "Unwrap lines"
                    } else {
                        "Wrap lines"
                    })
                })
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground)
                .number_of_lines(1u32),
            )
    };

    let copy_btn = {
        let table_copy = Rc::clone(&table_rc);
        button()
            .test_id("md-table-copy-btn")
            .accessibility_label("Copy table")
            .tooltip(bar_tooltip("Copy table in the selected format"))
            .on_press(move || {
                let fmt = selected_format.get_untracked();
                let payload = format_table(&table_copy, fmt);
                drop(set_clipboard_text(payload));
                let seq = copy_seq.get_untracked().wrapping_add(1);
                copy_seq.set(seq);
                copied.set(true);
                spawn(async move {
                    timer(Duration::from_millis(1600)).await;
                    if copy_seq.get_untracked() == seq {
                        copied.set(false);
                    }
                });
            })
            .cursor(Cursor::Pointer)
            .h(px(26.0))
            .px(px(8.0))
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_curve(BorderCurve::Continuous)
            .hover(|s| s.bg(move || theme().accent))
            .active(|s| s.bg(move || theme().foreground.opacity(0.12)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(dynamic(move || {
                if copied.get() {
                    icon_view_tinted(Icon::Check, 14.0, move || theme().primary).into_element()
                } else {
                    copy_icon_view(14.0, move || theme().muted_foreground).into_element()
                }
            }))
            .child(
                text(move || SharedString::from(if copied.get() { "Copied" } else { "Copy" }))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if copied.get() {
                            theme().primary
                        } else {
                            theme().muted_foreground
                        }
                    })
                    .number_of_lines(1u32),
            )
    };

    let header = view()
        .w_full()
        .min_h(px(38.0))
        .px(px(14.0))
        .py(px(6.0))
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .bg(move || theme().muted.opacity(0.45))
        .border_b_1()
        .border_color(move || theme().border.opacity(0.75))
        .child(
            text("Table")
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground)
                .number_of_lines(1u32),
        )
        .child(
            view()
                .ml(px(6.0))
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(move || theme().background.opacity(0.7))
                .border_1()
                .border_color(move || theme().border.opacity(0.7))
                .child(
                    text(dims_label)
                        .tabular_nums()
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(view().flex_1().min_w(px(8.0)))
        .child(format_picker)
        .child(header_vertical_divider())
        .child(wrap_btn)
        .child(header_vertical_divider())
        .child(copy_btn);

    let (weights, nowrap_widths) = compute_table_column_metrics(&table_rc);
    let weights_rc = Rc::new(weights);
    let nowrap_rc = Rc::new(nowrap_widths);
    let total_nowrap_w: f32 = nowrap_rc.iter().sum();
    let min_wrapped_w: f32 = cols as f32 * 84.0;

    let table_body_rc = Rc::clone(&table_rc);
    let body = dynamic(move || {
        let is_wrapped = wrap_lines.get();
        let nowrap = !is_wrapped;
        let has_head = !table_body_rc.head.is_empty();
        let total_rows = usize::from(has_head) + table_body_rc.rows.len();

        let build_row = |row_idx: usize, is_header: bool, cells: &[TableCell]| -> AnyElement {
            let is_last = row_idx + 1 == total_rows;
            let mut placed: Vec<(usize, usize, &[Inline])> = Vec::with_capacity(cols);
            let mut col = 0usize;
            for cell in cells {
                if col >= cols {
                    break;
                }
                let span = cell.span().min(cols - col);
                placed.push((col, span, cell.content.as_slice()));
                col += span;
            }
            while col < cols {
                placed.push((col, 1, &[]));
                col += 1;
            }

            let cell_views: Vec<AnyElement> = placed
                .into_iter()
                .map(|(c, span, content)| {
                    let align = table_body_rc.align.get(c).copied().unwrap_or_default();
                    let is_last_col = c + span >= cols;
                    let mut cell_box = view()
                        .px(px(12.0))
                        .py(px(if is_header { 8.0 } else { 7.5 }))
                        .when(!is_last_col, |v| {
                            v.border_r_1()
                                .border_color(move || theme().border.opacity(0.6))
                        })
                        .child(render_table_cell_content(content, align, is_header, nowrap));

                    if is_wrapped {
                        let weight_sum: f32 = weights_rc[c..c + span].iter().sum();
                        cell_box = cell_box
                            .flex_1()
                            .flex_grow(weight_sum.max(1.0))
                            .min_w(px(76.0 * span as f32));
                    } else {
                        let width_sum: f32 = nowrap_rc[c..c + span].iter().sum();
                        cell_box = cell_box.w(px(width_sum)).flex_shrink(0.0);
                    }
                    cell_box.into_element()
                })
                .collect();

            let striped = !is_header && row_idx % 2 == 0;
            view()
                .w_full()
                .flex_row()
                .items_stretch()
                .bg(move || {
                    if is_header {
                        theme().muted.opacity(0.55)
                    } else if striped {
                        theme().muted.opacity(0.22)
                    } else {
                        theme().card
                    }
                })
                .when(!is_header, |v| {
                    v.hover(|s| s.bg(move || theme().accent.opacity(0.45)))
                })
                .when(!is_last, |v| {
                    v.border_b_1()
                        .border_color(move || theme().border.opacity(0.75))
                })
                .children(cell_views)
                .into_element()
        };

        let mut rows_out: Vec<AnyElement> = Vec::with_capacity(total_rows);
        let mut idx = 0usize;
        if has_head {
            rows_out.push(build_row(idx, true, &table_body_rc.head));
            idx += 1;
        }
        for row in &table_body_rc.rows {
            rows_out.push(build_row(idx, false, row));
            idx += 1;
        }

        let min_w = if is_wrapped {
            min_wrapped_w
        } else {
            total_nowrap_w
        };
        scroll()
            .horizontal()
            .w_full()
            .child(
                view()
                    .w_full()
                    .min_w(px(min_w))
                    .flex_col()
                    .children(rows_out),
            )
            .into_element()
    });

    view()
        .test_id("md-table-card")
        .w_full()
        .flex_col()
        .overflow_hidden()
        .rounded(px(10.0))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .child(header)
        .child(body)
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_opening_fence_language_preserving_meta_indent_and_crlf() {
        let src = "# Title\r\n```rust title=\"demo.rs\"\r\nfn main() {}\r\n```\r\n";
        let to_py = set_markdown_code_block_language(src, 2, "python");
        assert_eq!(
            to_py,
            "# Title\r\n```python title=\"demo.rs\"\r\nfn main() {}\r\n```\r\n"
        );

        let to_plain = set_markdown_code_block_language(&to_py, 2, "text");
        assert_eq!(
            to_plain,
            "# Title\r\n``` title=\"demo.rs\"\r\nfn main() {}\r\n```\r\n"
        );

        let bare = "```\nhello\n```\n";
        assert_eq!(
            set_markdown_code_block_language(bare, 1, "powershell"),
            "```powershell\nhello\n```\n"
        );

        let quoted = "> ~~~\n> x = 1\n> ~~~\n";
        assert_eq!(
            set_markdown_code_block_language(quoted, 1, "python"),
            "> ~~~python\n> x = 1\n> ~~~\n"
        );

        // Non-fence lines are safely left untouched.
        assert_eq!(set_markdown_code_block_language(bare, 2, "rust"), bare);
        assert_eq!(set_markdown_code_block_language(bare, 0, "rust"), bare);
    }

    #[test]
    fn formats_tables_to_all_supported_copy_formats() {
        let mut table = Table::default();
        table.align = vec![ColumnAlign::Left, ColumnAlign::Right];
        table.head = vec![
            TableCell::new(vec![Inline::text("Language")]),
            TableCell::new(vec![Inline::text("Speed")]),
        ];
        table.rows = vec![vec![
            TableCell::new(vec![Inline::text("Rust, Native")]),
            TableCell::new(vec![Inline::text("100%")]),
        ]];

        let md = format_table(&table, TableCopyFormat::Markdown);
        assert!(md.contains("| Language | Speed |"));
        assert!(md.contains("| :--- | ---: |"));
        assert!(md.contains("| Rust, Native | 100% |"));

        let csv = format_table(&table, TableCopyFormat::Csv);
        assert_eq!(csv, "Language,Speed\n\"Rust, Native\",100%");

        let tsv = format_table(&table, TableCopyFormat::Tsv);
        assert_eq!(tsv, "Language\tSpeed\nRust, Native\t100%");

        let html = format_table(&table, TableCopyFormat::Html);
        assert!(html.contains("<th align=\"left\">Language</th>"));
        assert!(html.contains("<td align=\"right\">100%</td>"));

        let latex = format_table(&table, TableCopyFormat::Latex);
        assert!(latex.contains("\\begin{tabular}{lr}"));
        assert!(latex.contains("100\\%"));

        let typst = format_table(&table, TableCopyFormat::Typst);
        assert!(typst.contains("#table("));
        assert!(typst.contains("align: (left, right)"));

        let json = format_table(&table, TableCopyFormat::Json);
        assert!(json.contains("\"Language\": \"Rust, Native\""));
        assert!(json.contains("\"Speed\": \"100%\""));
    }

    #[test]
    fn search_table_formats_ranks_exact_and_alias_matches() {
        assert_eq!(search_table_formats("").len(), TableCopyFormat::ALL.len());
        assert_eq!(search_table_formats("csv"), vec![TableCopyFormat::Csv]);
        assert_eq!(search_table_formats("tex"), vec![TableCopyFormat::Latex]);
        assert_eq!(search_table_formats("md"), vec![TableCopyFormat::Markdown]);
    }
}
