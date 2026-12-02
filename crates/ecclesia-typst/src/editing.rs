//! Pure-Rust Typst smart editing, list formatting, and math helper engine.
//!
//! Delivers full parity with `CFiggers/typst-companion` (fixing all known upstream list,
//! renumbering, pagebreak, raw/math guard, toggle-unwrap, and multi-cursor UTF-16 shift bugs)
//! together with `typst-math` matrix snippet generation and inline math wrapping.
//!
//! All [`TextEdit`] ranges in an [`EditPlan`] are expressed in original-document 0-based
//! `(line, utf16_col)` coordinates and are strictly non-overlapping so callers can apply them
//! as a single atomic undo transaction. All resulting selections in [`EditPlan::selections`]
//! are expressed in post-edit document coordinates.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Minimum clamped dimension for [`generate_typst_matrix_snippet`].
const MIN_MATRIX_DIM: usize = 1;
/// Maximum clamped dimension for [`generate_typst_matrix_snippet`].
const MAX_MATRIX_DIM: usize = 12;
/// Maximum Typst heading depth (`======`).
const MAX_HEADING_LEVEL: i32 = 6;
/// Byte/UTF-16 width of a Typst task checkbox prefix (`"[ ] "` or `"[x] "`).
const CHECKBOX_LEN: usize = 4;

// =============================================================================
// Public Types
// =============================================================================

/// A 0-based line and 0-based UTF-16 code-unit column position in a document.
///
/// Mirrors `nsh_base::EditorPosition` and the LSP `Position` coordinate system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct EditPosition {
    /// 0-based line index.
    pub line: u32,
    /// 0-based UTF-16 code-unit column offset within the line.
    pub col: u32,
}

impl EditPosition {
    /// Creates a new [`EditPosition`] at the given 0-based `line` and UTF-16 `col`.
    #[must_use]
    pub const fn new(line: u32, col: u32) -> Self {
        Self { line, col }
    }
}

/// A half-open `[start, end)` range in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct EditRange {
    /// Inclusive start position.
    pub start: EditPosition,
    /// Exclusive end position.
    pub end: EditPosition,
}

impl EditRange {
    /// Creates a new [`EditRange`] spanning from `start` to `end`.
    #[must_use]
    pub const fn new(start: EditPosition, end: EditPosition) -> Self {
        Self { start, end }
    }

    /// Creates a zero-width (collapsed) caret range at `pos`.
    #[must_use]
    pub const fn collapsed(pos: EditPosition) -> Self {
        Self {
            start: pos,
            end: pos,
        }
    }

    /// Returns `true` when `start == end` (an empty caret selection).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.start.line == self.end.line && self.start.col == self.end.col
    }

    /// Returns a copy of this range with `start <= end`.
    #[must_use]
    pub fn normalized(self) -> Self {
        if self.start <= self.end {
            self
        } else {
            Self {
                start: self.end,
                end: self.start,
            }
        }
    }
}

/// A single text replacement expressed in original-document coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextEdit {
    /// Range in the original document to replace.
    pub range: EditRange,
    /// Replacement text inserted in place of `range`.
    pub new_text: String,
}

/// An atomic batch of non-overlapping text edits and resulting post-edit selections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditPlan {
    /// Non-overlapping edits in original-document coordinates.
    pub edits: Vec<TextEdit>,
    /// Resulting cursor/selection ranges in post-edit document coordinates.
    pub selections: Vec<EditRange>,
}

impl EditPlan {
    /// Applies all [`Self::edits`] to `source` and returns the resulting document text.
    ///
    /// Edits are applied in reverse document order so earlier original-document offsets remain
    /// valid throughout application.
    #[must_use]
    pub fn apply(&self, source: &str) -> String {
        apply_text_edits(source, &self.edits)
    }
}

/// Preferred marker style for Typst ordered lists (enums).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OrderedMarker {
    /// Explicit numeric markers (`1. `, `2. `, `3. `).
    #[default]
    Numbered,
    /// Typst auto-numbered enum markers (`+ `).
    Plus,
}

/// Configuration options controlling smart list editing and automatic renumbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListEditConfig {
    /// Whether numeric ordered lists (`1. `, `2. `) are automatically renumbered after edits.
    pub auto_renumber: bool,
    /// Preferred marker style when continuing or renumbering ordered lists.
    pub ordered_marker: OrderedMarker,
    /// When `true`, indenting aligns a sublist under its parent item's content column.
    pub adaptive_indent: bool,
    /// Spaces per indentation level when `adaptive_indent` is `false` or no parent exists.
    pub tab_size: u32,
}

impl Default for ListEditConfig {
    fn default() -> Self {
        Self {
            auto_renumber: true,
            ordered_marker: OrderedMarker::Numbered,
            adaptive_indent: false,
            tab_size: 2,
        }
    }
}

/// Supported Typst inline formatting constructs for [`toggle_inline_wrap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InlineFormatKind {
    /// Strong emphasis: `*text*`.
    Bold,
    /// Emphasis: `_text_`.
    Italic,
    /// Underline function: `#underline[text]`.
    Underline,
    /// Highlight function: `#highlight[text]`.
    Highlight,
    /// Strikethrough function: `#strike[text]`.
    Strikethrough,
    /// Superscript function: `#super[text]`.
    Superscript,
    /// Subscript function: `#sub[text]`.
    Subscript,
    /// Inline raw code: `` `text` ``.
    InlineCode,
    /// Inline math: `$text$`.
    InlineMath,
}

impl InlineFormatKind {
    /// Returns the `(opening, closing)` Typst delimiter pair for this formatting kind.
    #[must_use]
    pub const fn delimiters(self) -> (&'static str, &'static str) {
        match self {
            Self::Bold => ("*", "*"),
            Self::Italic => ("_", "_"),
            Self::Underline => ("#underline[", "]"),
            Self::Highlight => ("#highlight[", "]"),
            Self::Strikethrough => ("#strike[", "]"),
            Self::Superscript => ("#super[", "]"),
            Self::Subscript => ("#sub[", "]"),
            Self::InlineCode => ("`", "`"),
            Self::InlineMath => ("$", "$"),
        }
    }
}

// =============================================================================
// Internal Document & UTF-16 Utilities
// =============================================================================

#[derive(Debug, Clone, Copy)]
struct LineSlice<'a> {
    text: &'a str,
    start_byte: usize,
}

fn split_lines(source: &str) -> Vec<LineSlice<'_>> {
    let mut lines = Vec::new();
    let mut offset = 0usize;
    for raw_line in source.split('\n') {
        let text = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        lines.push(LineSlice {
            text,
            start_byte: offset,
        });
        offset = offset.saturating_add(raw_line.len()).saturating_add(1);
    }
    if lines.is_empty() {
        lines.push(LineSlice {
            text: "",
            start_byte: 0,
        });
    }
    lines
}

fn usize_to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn u32_to_usize(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

fn i64_to_u32_clamped(value: i64) -> u32 {
    if value <= 0 {
        0
    } else {
        u32::try_from(value).unwrap_or(u32::MAX)
    }
}

fn utf16_len(text: &str) -> u32 {
    usize_to_u32(text.chars().map(char::len_utf16).sum())
}

fn utf16_col_to_byte(line: &str, col: u32) -> usize {
    let target = u32_to_usize(col);
    let mut acc = 0usize;
    for (byte_idx, ch) in line.char_indices() {
        if acc >= target {
            return byte_idx;
        }
        let next_acc = acc.saturating_add(ch.len_utf16());
        if next_acc > target {
            // Column falls inside a UTF-16 surrogate pair; snap cleanly to the char start.
            return byte_idx;
        }
        acc = next_acc;
    }
    line.len()
}

fn byte_to_utf16_col(line: &str, byte_idx: usize) -> u32 {
    let clamped = byte_idx.min(line.len());
    let mut acc = 0usize;
    for (idx, ch) in line.char_indices() {
        if idx >= clamped {
            break;
        }
        acc = acc.saturating_add(ch.len_utf16());
    }
    usize_to_u32(acc)
}

fn clamp_position(lines: &[LineSlice<'_>], pos: EditPosition) -> EditPosition {
    let max_line = lines.len().saturating_sub(1);
    let line_idx = u32_to_usize(pos.line).min(max_line);
    let max_col = utf16_len(lines[line_idx].text);
    EditPosition {
        line: usize_to_u32(line_idx),
        col: pos.col.min(max_col),
    }
}

fn clamp_range(lines: &[LineSlice<'_>], range: EditRange) -> EditRange {
    let norm = range.normalized();
    EditRange {
        start: clamp_position(lines, norm.start),
        end: clamp_position(lines, norm.end),
    }
}

fn pos_to_byte_offset(lines: &[LineSlice<'_>], pos: EditPosition) -> usize {
    let clamped = clamp_position(lines, pos);
    let line = &lines[u32_to_usize(clamped.line)];
    line.start_byte
        .saturating_add(utf16_col_to_byte(line.text, clamped.col))
}

fn apply_text_edits(source: &str, edits: &[TextEdit]) -> String {
    if edits.is_empty() {
        return source.to_owned();
    }
    let lines = split_lines(source);
    let mut byte_edits: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|edit| {
            let norm = edit.range.normalized();
            let start = pos_to_byte_offset(&lines, norm.start);
            let end = pos_to_byte_offset(&lines, norm.end);
            (start, end, edit.new_text.as_str())
        })
        .collect();
    // Apply from end to start so byte offsets remain valid.
    byte_edits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let mut result = source.to_owned();
    for (start, end, replacement) in byte_edits {
        if start <= end && end <= result.len() {
            result.replace_range(start..end, replacement);
        }
    }
    result
}

// =============================================================================
// Raw Fence & Multi-Line Display Math Scanner
// =============================================================================

/// Scans lines `0..=line` to determine whether `line` lies inside a Typst raw fence
/// (`` ``` ``) or multi-line display math block (`$ ... $`).
///
/// Escaped `\$`, inline math `$x + y$`, inline code `` `$` ``, and `//` line comments are
/// handled accurately so list keybindings never misfire inside code or math blocks.
#[must_use]
pub fn is_in_raw_or_math_block(source: &str, line: u32) -> bool {
    let lines = split_lines(source);
    if lines.is_empty() {
        return false;
    }
    let target = u32_to_usize(line).min(lines.len().saturating_sub(1));
    let flags = scan_raw_and_math_lines(&lines, target);
    flags.get(target).copied().unwrap_or(false)
}

fn scan_raw_and_math_lines(lines: &[LineSlice<'_>], up_to_line: usize) -> Vec<bool> {
    let count = up_to_line.saturating_add(1).min(lines.len());
    let mut flags = Vec::with_capacity(count);
    let mut raw_fence_len: Option<usize> = None;
    let mut in_math = false;

    for slice in &lines[..count] {
        let started_in_block = raw_fence_len.is_some() || in_math;
        let has_content_before_close =
            advance_raw_math_state(slice.text, &mut raw_fence_len, &mut in_math);
        let ended_in_block = raw_fence_len.is_some() || in_math;
        let is_inside = ended_in_block || (started_in_block && has_content_before_close);
        flags.push(is_inside);
    }
    flags
}

/// Updates `(raw_fence_len, in_math)` across a single line.
///
/// Returns `true` if the line started inside a block and contained non-whitespace content
/// before the closing delimiter (e.g., `  + c $` on the closing line of a display math block).
fn advance_raw_math_state(
    line: &str,
    raw_fence_len: &mut Option<usize>,
    in_math: &mut bool,
) -> bool {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut saw_non_ws = false;
    let mut content_before_close = false;

    while i < len {
        if let Some(fence_n) = *raw_fence_len {
            if bytes[i] == b'`' {
                let run = count_consecutive(bytes, i, b'`');
                if run >= fence_n {
                    if saw_non_ws {
                        content_before_close = true;
                    }
                    *raw_fence_len = None;
                    i += run;
                    continue;
                }
                saw_non_ws = true;
                i += run;
                continue;
            }
            if !bytes[i].is_ascii_whitespace() {
                saw_non_ws = true;
            }
            i += 1;
            continue;
        }

        // Not inside a raw fence.
        if !*in_math && bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            // Typst line comment: ignore remainder of the line.
            break;
        }

        if bytes[i] == b'\\' {
            // Skip escaped character (e.g. `\$`, `\\`, `\``).
            saw_non_ws = true;
            i += 1;
            if i < len {
                let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
            continue;
        }

        if !*in_math && bytes[i] == b'`' {
            let run = count_consecutive(bytes, i, b'`');
            if run >= 3 {
                // Check for a matching closing run on the same line (single-line raw block).
                if let Some(close_end) = find_closing_backticks(bytes, i + run, run) {
                    saw_non_ws = true;
                    i = close_end;
                    continue;
                }
                *raw_fence_len = Some(run);
                break;
            }
            if run == 2 {
                // Empty Typst raw literal `` ``.
                saw_non_ws = true;
                i += 2;
                continue;
            }
            // Single-backtick inline raw span: skip until closing single backtick on this line.
            saw_non_ws = true;
            i += 1;
            while i < len && bytes[i] != b'`' {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            continue;
        }

        if bytes[i] == b'$' {
            if *in_math {
                if saw_non_ws {
                    content_before_close = true;
                }
                *in_math = false;
            } else {
                *in_math = true;
            }
            saw_non_ws = true;
            i += 1;
            continue;
        }

        if !bytes[i].is_ascii_whitespace() {
            saw_non_ws = true;
        }
        i += 1;
    }

    content_before_close
}

fn count_consecutive(bytes: &[u8], start: usize, target: u8) -> usize {
    let mut count = 0usize;
    while start + count < bytes.len() && bytes[start + count] == target {
        count += 1;
    }
    count
}

fn find_closing_backticks(bytes: &[u8], start: usize, needed: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = count_consecutive(bytes, i, b'`');
            if run >= needed {
                return Some(i + run);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

// =============================================================================
// Typst List & Heading Parsing
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet,
    PlusEnum,
    NumberedEnum {
        number: u64,
        digits_len: usize,
    },
    Term {
        /// `true` when the line has a non-empty term before `:` (e.g. `/ Term: desc`).
        has_term: bool,
    },
}

#[derive(Debug, Clone, Copy)]
struct ParsedListLine<'a> {
    indent: &'a str,
    indent_bytes: usize,
    indent_col: u32,
    kind: ListKind,
    /// Number of spaces/tabs immediately after the list marker symbol (`-`, `+`, `N.`).
    post_marker_spaces: usize,
    /// Byte offset right after marker + trailing spaces (where checkbox or content begins).
    marker_end_bytes: usize,
    /// UTF-16 column right after marker + trailing spaces.
    marker_end_col: u32,
    /// Whether an optional task checkbox (`[ ] `, `[x] `, `[X] `) follows the marker.
    has_checkbox: bool,
    /// UTF-16 column where item content begins (after marker and optional checkbox).
    content_start_col: u32,
    /// Slice of item content after marker and optional checkbox.
    content: &'a str,
}

impl ParsedListLine<'_> {
    fn is_empty_item(&self) -> bool {
        match self.kind {
            ListKind::Term { has_term: true } => false,
            ListKind::Bullet
            | ListKind::PlusEnum
            | ListKind::NumberedEnum { .. }
            | ListKind::Term { has_term: false } => self.content.trim().is_empty(),
        }
    }

    fn indent_width(&self, tab_size: u32) -> usize {
        visual_indent_width(self.indent, tab_size)
    }
}

fn visual_indent_width(indent: &str, tab_size: u32) -> usize {
    let tab = u32_to_usize(tab_size.max(1));
    let mut width = 0usize;
    for b in indent.bytes() {
        if b == b'\t' {
            width = width.saturating_add(tab);
        } else {
            width = width.saturating_add(1);
        }
    }
    width
}

fn leading_indent(line: &str) -> &str {
    let end = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    &line[..end]
}

fn parse_checkbox(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    bytes.len() >= CHECKBOX_LEN
        && bytes[0] == b'['
        && matches!(bytes[1], b' ' | b'x' | b'X')
        && bytes[2] == b']'
        && bytes[3] == b' '
}

/// Returns `true` if `line_text` is a genuine Typst list item line.
///
/// Recognizes ONLY genuine Typst list markers:
/// - `- ` (unordered bullet list)
/// - `+ ` (auto-numbered enum)
/// - `1. ` (explicit numeric enum)
/// - `/ term: ` (Typst term list, as well as an empty `/ ` term-list continuation marker)
///
/// Optional task checkboxes (`[ ] ` / `[x] ` / `[X] `) are supported after the marker.
/// Explicitly rejects Markdown-only markers such as `* ` (strong emphasis in Typst) and `1) `.
#[must_use]
pub fn is_typst_list_line(line_text: &str) -> bool {
    let clean = line_text.strip_suffix('\r').unwrap_or(line_text);
    parse_list_line(clean).is_some()
}

fn parse_list_line(line: &str) -> Option<ParsedListLine<'_>> {
    let indent = leading_indent(line);
    let indent_bytes = indent.len();
    let rest = &line[indent_bytes..];
    let bytes = rest.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let (kind, marker_core_len, post_spaces) = if bytes[0] == b'-' {
        let spaces = count_horizontal_ws(bytes, 1);
        if spaces == 0 {
            return None;
        }
        (ListKind::Bullet, 1usize, spaces)
    } else if bytes[0] == b'+' {
        let spaces = count_horizontal_ws(bytes, 1);
        if spaces == 0 {
            return None;
        }
        (ListKind::PlusEnum, 1usize, spaces)
    } else if bytes[0].is_ascii_digit() {
        let digits_len = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if bytes.get(digits_len) != Some(&b'.') {
            return None;
        }
        let spaces = count_horizontal_ws(bytes, digits_len + 1);
        if spaces == 0 {
            return None;
        }
        let number = rest[..digits_len].parse::<u64>().ok()?;
        (
            ListKind::NumberedEnum { number, digits_len },
            digits_len + 1,
            spaces,
        )
    } else if bytes[0] == b'/' {
        let spaces_after_slash = count_horizontal_ws(bytes, 1);
        if spaces_after_slash == 0 {
            return None;
        }
        let after_slash = &rest[1 + spaces_after_slash..];
        if after_slash.is_empty() {
            // Bare `/ ` empty term-list continuation line.
            (
                ListKind::Term { has_term: false },
                1usize,
                spaces_after_slash,
            )
        } else {
            let colon_rel = find_unescaped_colon(after_slash)?;
            let term_part = &after_slash[..colon_rel];
            let has_term = !term_part.trim().is_empty();
            let after_colon_idx = 1 + spaces_after_slash + colon_rel + 1;
            let spaces_after_colon = count_horizontal_ws(bytes, after_colon_idx);
            // Require whitespace after `:` OR end of line (rejects `/ foo:bar`).
            if spaces_after_colon == 0 && after_colon_idx < bytes.len() {
                return None;
            }
            (
                ListKind::Term { has_term },
                after_colon_idx,
                spaces_after_colon,
            )
        }
    } else {
        return None;
    };

    let marker_end_bytes = indent_bytes + marker_core_len + post_spaces;
    let after_marker = &line[marker_end_bytes..];
    let has_checkbox = parse_checkbox(after_marker);
    let content_start_bytes = if has_checkbox {
        marker_end_bytes + CHECKBOX_LEN
    } else {
        marker_end_bytes
    };

    Some(ParsedListLine {
        indent,
        indent_bytes,
        indent_col: byte_to_utf16_col(line, indent_bytes),
        kind,
        post_marker_spaces: post_spaces,
        marker_end_bytes,
        marker_end_col: byte_to_utf16_col(line, marker_end_bytes),
        has_checkbox,
        content_start_col: byte_to_utf16_col(line, content_start_bytes),
        content: &line[content_start_bytes..],
    })
}

fn count_horizontal_ws(bytes: &[u8], start: usize) -> usize {
    let mut count = 0usize;
    while start + count < bytes.len() && matches!(bytes[start + count], b' ' | b'\t') {
        count += 1;
    }
    count
}

fn find_unescaped_colon(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = i.saturating_add(2);
            continue;
        }
        if bytes[i] == b':' {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[derive(Debug, Clone, Copy)]
struct ParsedHeading {
    level: usize,
    /// UTF-16 column immediately after the `=`s and single separating space (if present).
    prefix_end_col: u32,
}

fn parse_typst_heading(line: &str) -> Option<ParsedHeading> {
    let indent = leading_indent(line);
    let rest = &line[indent.len()..];
    let eq_count = rest.bytes().take_while(|&b| b == b'=').count();
    if eq_count == 0 {
        return None;
    }
    let after_eq = &rest[eq_count..];
    let has_sep_space = after_eq.starts_with(' ') || after_eq.starts_with('\t');
    if !after_eq.is_empty() && !has_sep_space {
        return None;
    }
    let extra_space = usize::from(has_sep_space);
    let prefix_end_col = byte_to_utf16_col(line, indent.len() + eq_count + extra_space);
    Some(ParsedHeading {
        level: eq_count,
        prefix_end_col,
    })
}

fn is_typst_heading(line: &str) -> bool {
    parse_typst_heading(line).is_some()
}

fn aligned_ordered_spaces(old_spaces: usize, old_digits: usize, next_number: u64) -> usize {
    let new_digits = digit_count(next_number);
    if new_digits > old_digits {
        old_spaces.saturating_sub(new_digits - old_digits).max(1)
    } else {
        old_spaces.max(1)
    }
}

fn digit_count(mut n: u64) -> usize {
    let mut count = 1usize;
    while n >= 10 {
        n /= 10;
        count += 1;
    }
    count
}

fn next_continuation_prefix(parsed: &ParsedListLine<'_>, cfg: ListEditConfig) -> String {
    let mut prefix = String::new();
    prefix.push_str(parsed.indent);
    match parsed.kind {
        ListKind::Bullet => {
            prefix.push('-');
            push_spaces(&mut prefix, parsed.post_marker_spaces.max(1));
        }
        ListKind::PlusEnum => {
            prefix.push('+');
            push_spaces(&mut prefix, parsed.post_marker_spaces.max(1));
        }
        ListKind::NumberedEnum { number, digits_len } => {
            if cfg.ordered_marker == OrderedMarker::Plus {
                prefix.push_str("+ ");
            } else {
                let next_num = number.saturating_add(1);
                let spaces =
                    aligned_ordered_spaces(parsed.post_marker_spaces, digits_len, next_num);
                let _ = write!(prefix, "{next_num}.");
                push_spaces(&mut prefix, spaces);
            }
        }
        ListKind::Term { .. } => {
            prefix.push_str("/ ");
        }
    }
    if parsed.has_checkbox {
        prefix.push_str("[ ] ");
    }
    prefix
}

fn push_spaces(buf: &mut String, count: usize) {
    for _ in 0..count {
        buf.push(' ');
    }
}

// =============================================================================
// Ordered List Renumbering & Atomic Batching
// =============================================================================

/// Computes a single-pass, batched set of [`TextEdit`]s that renumbers the ordered numeric
/// list block containing `start_line`.
///
/// - Respects `cfg.auto_renumber` and `cfg.ordered_marker` (returns an empty vector when
///   `auto_renumber` is `false` or `OrderedMarker::Plus` is selected).
/// - Stops at Typst headings (`= ...`, `== ...`), and NEVER stops at Typst `#` function calls
///   (`#let`, `#emph[...]`, `#set`, etc.).
/// - Skips lines inside raw fences (`` ``` ``) and multi-line display math (`$ ... $`).
/// - Tracks nested indentation levels independently in a single linear pass.
#[must_use]
pub fn renumber_ordered_lists(
    source: &str,
    start_line: u32,
    cfg: &ListEditConfig,
) -> Vec<TextEdit> {
    if !cfg.auto_renumber || cfg.ordered_marker == OrderedMarker::Plus {
        return Vec::new();
    }
    let lines = split_lines(source);
    if lines.is_empty() {
        return Vec::new();
    }
    let anchor = u32_to_usize(start_line).min(lines.len().saturating_sub(1));
    let raw_or_math = scan_raw_and_math_lines(&lines, lines.len().saturating_sub(1));
    renumber_block_in_lines(&lines, &raw_or_math, anchor, *cfg)
}

fn renumber_block_in_lines(
    lines: &[LineSlice<'_>],
    raw_or_math: &[bool],
    anchor: usize,
    cfg: ListEditConfig,
) -> Vec<TextEdit> {
    let block_start = find_list_block_start(lines, raw_or_math, anchor, cfg.tab_size);
    let mut edits = Vec::new();
    // Stack of (visual_indent_width, next_expected_number).
    let mut stack: Vec<(usize, u64)> = Vec::new();
    let mut seen_list_item = false;
    let mut prev_was_blank = false;

    for idx in block_start..lines.len() {
        let text = lines[idx].text;
        if raw_or_math[idx] {
            continue;
        }
        if is_typst_heading(text) {
            break;
        }
        if text.trim().is_empty() {
            prev_was_blank = true;
            continue;
        }
        if let Some(parsed) = parse_list_line(text) {
            seen_list_item = true;
            prev_was_blank = false;
            let width = parsed.indent_width(cfg.tab_size);

            while stack.last().is_some_and(|&(w, _)| w > width) {
                stack.pop();
            }

            match parsed.kind {
                ListKind::NumberedEnum { number, digits_len } => {
                    let expected = if let Some(top) = stack.last_mut()
                        && top.0 == width
                    {
                        let n = top.1;
                        top.1 = top.1.saturating_add(1);
                        n
                    } else {
                        stack.push((width, 2));
                        1
                    };

                    if number != expected {
                        let new_spaces =
                            aligned_ordered_spaces(parsed.post_marker_spaces, digits_len, expected);
                        let mut new_marker = format!("{expected}.");
                        push_spaces(&mut new_marker, new_spaces);
                        let old_slice = &text[parsed.indent_bytes..parsed.marker_end_bytes];
                        if new_marker != old_slice {
                            edits.push(TextEdit {
                                range: EditRange::new(
                                    EditPosition::new(usize_to_u32(idx), parsed.indent_col),
                                    EditPosition::new(usize_to_u32(idx), parsed.marker_end_col),
                                ),
                                new_text: new_marker,
                            });
                        }
                    }
                }
                ListKind::Bullet | ListKind::PlusEnum | ListKind::Term { .. } => {
                    if stack.last().is_some_and(|&(w, _)| w == width) {
                        stack.pop();
                    }
                }
            }
            continue;
        }

        let trimmed = text.trim_start();
        let width = visual_indent_width(leading_indent(text), cfg.tab_size);
        if trimmed.starts_with('#') {
            // Typst `#` function calls never terminate a list block.
            prev_was_blank = false;
            continue;
        }
        if prev_was_blank && width == 0 && seen_list_item {
            break;
        }
        if width == 0 && !seen_list_item && idx > anchor {
            break;
        }
        prev_was_blank = false;
    }

    edits
}

fn find_list_block_start(
    lines: &[LineSlice<'_>],
    raw_or_math: &[bool],
    anchor: usize,
    tab_size: u32,
) -> usize {
    let mut start = anchor;
    let mut idx = anchor;
    while idx > 0 {
        let prev = idx - 1;
        let text = lines[prev].text;
        if raw_or_math[prev] {
            idx = prev;
            continue;
        }
        if is_typst_heading(text) {
            break;
        }
        if text.trim().is_empty() {
            // Look past blank lines to see if a list continues above them.
            let mut probe = prev;
            let mut found_above = false;
            while probe > 0 {
                probe -= 1;
                let probe_text = lines[probe].text;
                if raw_or_math[probe] || probe_text.trim().is_empty() {
                    continue;
                }
                if is_typst_heading(probe_text) {
                    break;
                }
                if parse_list_line(probe_text).is_some()
                    || probe_text.trim_start().starts_with('#')
                    || visual_indent_width(leading_indent(probe_text), tab_size) > 0
                {
                    found_above = true;
                }
                break;
            }
            if found_above {
                idx = prev;
                continue;
            }
            break;
        }
        if parse_list_line(text).is_some() {
            start = prev;
            idx = prev;
            continue;
        }
        let trimmed = text.trim_start();
        let width = visual_indent_width(leading_indent(text), tab_size);
        if trimmed.starts_with('#') || width > 0 {
            idx = prev;
            continue;
        }
        // Root-level plain prose: only keep walking up if attached directly to a list above
        // without an intervening blank line.
        if prev > 0 && !lines[prev - 1].text.trim().is_empty() {
            idx = prev;
            continue;
        }
        break;
    }
    start
}

/// Renumbers all ordered list blocks touched by `anchor_lines` on a post-primary-edit document
/// where every line `i` maps 1-to-1 to original line `i`, then emits minimal non-overlapping
/// [`TextEdit`]s against `source` and adjusts `selections` for any renumbering marker width deltas.
fn finalize_same_line_plan(
    source: &str,
    primary_edits: &[TextEdit],
    mut selections: Vec<EditRange>,
    anchor_lines: &[u32],
    cfg: ListEditConfig,
) -> EditPlan {
    let intermediate = apply_text_edits(source, primary_edits);

    // Collect renumbering edits across all affected blocks (deduplicated by line).
    let mut renumber_by_line: BTreeMap<u32, TextEdit> = BTreeMap::new();
    if cfg.auto_renumber && cfg.ordered_marker == OrderedMarker::Numbered {
        for &anchor in anchor_lines {
            for edit in renumber_ordered_lists(&intermediate, anchor, &cfg) {
                renumber_by_line
                    .entry(edit.range.start.line)
                    .or_insert(edit);
            }
        }
    }

    if renumber_by_line.is_empty() {
        return EditPlan {
            edits: primary_edits.to_vec(),
            selections,
        };
    }

    // Adjust post-primary selections for any renumber edits on those lines.
    for edit in renumber_by_line.values() {
        adjust_selections_for_single_line_edit(&mut selections, edit);
    }

    let renumber_edits: Vec<TextEdit> = renumber_by_line.into_values().collect();
    let final_doc = apply_text_edits(&intermediate, &renumber_edits);

    // Compute minimal per-line diffs between `source` and `final_doc` (guaranteed 1-to-1 lines).
    let orig_lines = split_lines(source);
    let final_lines = split_lines(&final_doc);
    let mut edits = Vec::new();
    for (idx, (orig, fin)) in orig_lines.iter().zip(final_lines.iter()).enumerate() {
        if let Some(edit) = diff_single_line(usize_to_u32(idx), orig.text, fin.text) {
            edits.push(edit);
        }
    }

    EditPlan { edits, selections }
}

/// Renumbers the ordered list block after a single-line insertion edit on `split_line`,
/// batching all renumbering edits cleanly into original-document coordinates in one [`EditPlan`].
fn finalize_inserted_line_plan(
    source: &str,
    mut primary_edit: TextEdit,
    mut cursor: EditPosition,
    split_line: u32,
    cfg: ListEditConfig,
) -> EditPlan {
    if !cfg.auto_renumber || cfg.ordered_marker == OrderedMarker::Plus {
        return EditPlan {
            edits: vec![primary_edit],
            selections: vec![EditRange::collapsed(cursor)],
        };
    }

    let intermediate = apply_text_edits(source, std::slice::from_ref(&primary_edit));
    let new_line_idx = split_line.saturating_add(1);
    let renumber_edits = renumber_ordered_lists(&intermediate, new_line_idx, &cfg);
    if renumber_edits.is_empty() {
        return EditPlan {
            edits: vec![primary_edit],
            selections: vec![EditRange::collapsed(cursor)],
        };
    }

    let mut final_edits: Vec<TextEdit> = Vec::with_capacity(renumber_edits.len() + 1);
    let mut split_line_renumber: Option<TextEdit> = None;

    for edit in renumber_edits {
        let virt_line = edit.range.start.line;
        match virt_line.cmp(&new_line_idx) {
            Ordering::Equal => {
                // The newly inserted line itself was renumbered: patch `primary_edit.new_text`
                // directly and shift the cursor on that line.
                if let Some((before_nl, new_line_text)) = primary_edit.new_text.split_once('\n') {
                    let start_b = utf16_col_to_byte(new_line_text, edit.range.start.col);
                    let end_b = utf16_col_to_byte(new_line_text, edit.range.end.col);
                    let mut patched =
                        String::with_capacity(primary_edit.new_text.len() + edit.new_text.len());
                    patched.push_str(before_nl);
                    patched.push('\n');
                    patched.push_str(&new_line_text[..start_b]);
                    patched.push_str(&edit.new_text);
                    patched.push_str(&new_line_text[end_b..]);
                    primary_edit.new_text = patched;

                    let old_len = i64::from(edit.range.end.col) - i64::from(edit.range.start.col);
                    let new_len = i64::from(utf16_len(&edit.new_text));
                    if cursor.line == new_line_idx && cursor.col >= edit.range.end.col {
                        cursor.col =
                            i64_to_u32_clamped(i64::from(cursor.col) + (new_len - old_len));
                    }
                }
            }
            Ordering::Less => {
                if virt_line == split_line {
                    split_line_renumber = Some(edit);
                } else {
                    final_edits.push(edit);
                }
            }
            Ordering::Greater => {
                // Virtual lines after `new_line_idx` correspond to original `virt_line - 1`.
                let orig_line = virt_line - 1;
                final_edits.push(TextEdit {
                    range: EditRange::new(
                        EditPosition::new(orig_line, edit.range.start.col),
                        EditPosition::new(orig_line, edit.range.end.col),
                    ),
                    new_text: edit.new_text,
                });
            }
        }
    }

    if let Some(split_edit) = split_line_renumber {
        if split_edit.range.end.col <= primary_edit.range.start.col {
            final_edits.push(split_edit);
            final_edits.push(primary_edit);
        } else {
            // Merge overlapping edits on `split_line` (defensive fallback).
            let orig_lines = split_lines(source);
            let orig_line = orig_lines[u32_to_usize(split_line)].text;
            let split_b = utf16_col_to_byte(orig_line, primary_edit.range.start.col);
            let mut merged = apply_text_edits(orig_line, &[split_edit]);
            let insert_at = split_b.min(merged.len());
            merged.insert_str(insert_at, &primary_edit.new_text);
            final_edits.push(TextEdit {
                range: EditRange::new(
                    EditPosition::new(split_line, 0),
                    EditPosition::new(split_line, utf16_len(orig_line)),
                ),
                new_text: merged,
            });
        }
    } else {
        final_edits.push(primary_edit);
    }

    final_edits.sort_by_key(|e| (e.range.start, e.range.end));

    EditPlan {
        edits: final_edits,
        selections: vec![EditRange::collapsed(cursor)],
    }
}

fn diff_single_line(line: u32, orig: &str, updated: &str) -> Option<TextEdit> {
    if orig == updated {
        return None;
    }
    // Find longest common prefix on char boundaries.
    let mut prefix_bytes = 0usize;
    for (oc, uc) in orig.chars().zip(updated.chars()) {
        if oc != uc {
            break;
        }
        prefix_bytes += oc.len_utf8();
    }
    let orig_rem = &orig[prefix_bytes..];
    let upd_rem = &updated[prefix_bytes..];

    // Find longest common suffix on char boundaries.
    let mut suffix_bytes = 0usize;
    for (oc, uc) in orig_rem.chars().rev().zip(upd_rem.chars().rev()) {
        if oc != uc {
            break;
        }
        suffix_bytes += oc.len_utf8();
    }

    let orig_end_bytes = orig.len() - suffix_bytes;
    let upd_end_bytes = updated.len() - suffix_bytes;
    Some(TextEdit {
        range: EditRange::new(
            EditPosition::new(line, byte_to_utf16_col(orig, prefix_bytes)),
            EditPosition::new(line, byte_to_utf16_col(orig, orig_end_bytes)),
        ),
        new_text: updated[prefix_bytes..upd_end_bytes].to_owned(),
    })
}

fn adjust_selections_for_single_line_edit(selections: &mut [EditRange], edit: &TextEdit) {
    let line = edit.range.start.line;
    let start_col = edit.range.start.col;
    let end_col = edit.range.end.col;
    let new_len = utf16_len(&edit.new_text);
    let delta = i64::from(new_len) - (i64::from(end_col) - i64::from(start_col));

    let shift_pos = |pos: &mut EditPosition| {
        if pos.line != line {
            return;
        }
        if pos.col >= end_col {
            pos.col = i64_to_u32_clamped(i64::from(pos.col) + delta);
        } else if pos.col > start_col {
            pos.col = start_col.saturating_add(new_len);
        }
    };

    for sel in selections {
        shift_pos(&mut sel.start);
        shift_pos(&mut sel.end);
    }
}

// =============================================================================
// Indentation Helpers
// =============================================================================

fn compute_outdent_prefix(
    lines: &[LineSlice<'_>],
    raw_or_math: &[bool],
    line_idx: usize,
    indent: &str,
    cfg: ListEditConfig,
) -> String {
    let current_width = visual_indent_width(indent, cfg.tab_size);
    if current_width == 0 {
        return String::new();
    }
    if cfg.adaptive_indent
        && let Some(target_width) =
            find_ancestor_indent(lines, raw_or_math, line_idx, current_width, cfg.tab_size)
    {
        return " ".repeat(target_width);
    }
    // Remove one indentation step (or one trailing tab).
    if let Some(stripped) = indent.strip_suffix('\t') {
        return stripped.to_owned();
    }
    let step = u32_to_usize(cfg.tab_size.max(1));
    let new_width = current_width.saturating_sub(step);
    " ".repeat(new_width)
}

fn compute_indent_prefix(
    lines: &[LineSlice<'_>],
    raw_or_math: &[bool],
    line_idx: usize,
    indent: &str,
    cfg: ListEditConfig,
) -> String {
    let current_width = visual_indent_width(indent, cfg.tab_size);
    let step = u32_to_usize(cfg.tab_size.max(1));
    if cfg.adaptive_indent
        && let Some(parent_content_width) =
            find_parent_content_width(lines, raw_or_math, line_idx, current_width, cfg.tab_size)
        && parent_content_width > current_width
    {
        return " ".repeat(parent_content_width);
    }
    let mut out = String::with_capacity(indent.len() + step);
    out.push_str(indent);
    push_spaces(&mut out, step);
    out
}

fn find_parent_content_width(
    lines: &[LineSlice<'_>],
    raw_or_math: &[bool],
    line_idx: usize,
    current_width: usize,
    tab_size: u32,
) -> Option<usize> {
    let mut idx = line_idx;
    while idx > 0 {
        idx -= 1;
        if raw_or_math[idx] {
            continue;
        }
        let text = lines[idx].text;
        if is_typst_heading(text) {
            return None;
        }
        if text.trim().is_empty() {
            continue;
        }
        if let Some(parsed) = parse_list_line(text) {
            let parent_indent = parsed.indent_width(tab_size);
            if parent_indent <= current_width {
                let marker_and_cb = u32_to_usize(parsed.content_start_col - parsed.indent_col);
                return Some(parent_indent.saturating_add(marker_and_cb));
            }
        }
    }
    None
}

fn find_ancestor_indent(
    lines: &[LineSlice<'_>],
    raw_or_math: &[bool],
    line_idx: usize,
    current_width: usize,
    tab_size: u32,
) -> Option<usize> {
    let mut idx = line_idx;
    while idx > 0 {
        idx -= 1;
        if raw_or_math[idx] {
            continue;
        }
        let text = lines[idx].text;
        if is_typst_heading(text) {
            return None;
        }
        if text.trim().is_empty() {
            continue;
        }
        if let Some(parsed) = parse_list_line(text) {
            let parent_indent = parsed.indent_width(tab_size);
            if parent_indent < current_width {
                return Some(parent_indent);
            }
        }
    }
    None
}

// =============================================================================
// Smart List Key Handlers
// =============================================================================

/// Handles `Enter` on a Typst list line, returning `None` if normal editor behavior should run.
///
/// - Returns `None` inside raw fences or multi-line math blocks, on non-list lines, or when the
///   caret sits inside the marker prefix of a non-empty list item.
/// - Empty list item at root: clears the marker to exit the list and renumbers remaining items.
/// - Empty indented list item: outdents one level and renumbers.
/// - Non-empty list item: continues the list at `cursor` (incrementing numeric enums with
///   aligned spaces or emitting `+ ` in [`OrderedMarker::Plus`] mode, resetting `[x] ` to
///   `[ ] `) and batches ordered list renumbering into the same [`EditPlan`].
#[must_use]
pub fn handle_smart_enter(
    source: &str,
    cursor: EditPosition,
    cfg: &ListEditConfig,
) -> Option<EditPlan> {
    let lines = split_lines(source);
    let line_idx = u32_to_usize(cursor.line);
    if line_idx >= lines.len() {
        return None;
    }
    let raw_or_math = scan_raw_and_math_lines(&lines, lines.len().saturating_sub(1));
    if raw_or_math[line_idx] {
        return None;
    }
    let line_text = lines[line_idx].text;
    let parsed = parse_list_line(line_text)?;
    let line_u16 = utf16_len(line_text);
    let clamped_col = cursor.col.min(line_u16);

    if parsed.is_empty_item() {
        if clamped_col < parsed.indent_col {
            return None;
        }
        if parsed.indent_bytes == 0 {
            // Root empty list item -> delete marker cleanly to exit list + renumber.
            let edit = TextEdit {
                range: EditRange::new(
                    EditPosition::new(cursor.line, 0),
                    EditPosition::new(cursor.line, line_u16),
                ),
                new_text: String::new(),
            };
            let sel = vec![EditRange::collapsed(EditPosition::new(cursor.line, 0))];
            return Some(finalize_same_line_plan(
                source,
                &[edit],
                sel,
                &[cursor.line],
                *cfg,
            ));
        }
        // Indented empty list item -> outdent one level + renumber.
        let new_indent =
            compute_outdent_prefix(&lines, &raw_or_math, line_idx, parsed.indent, *cfg);
        let edit = TextEdit {
            range: EditRange::new(
                EditPosition::new(cursor.line, 0),
                EditPosition::new(cursor.line, parsed.indent_col),
            ),
            new_text: new_indent.clone(),
        };
        let delta = i64::from(utf16_len(&new_indent)) - i64::from(parsed.indent_col);
        let new_col = i64_to_u32_clamped(i64::from(parsed.content_start_col) + delta);
        let sel = vec![EditRange::collapsed(EditPosition::new(
            cursor.line,
            new_col,
        ))];
        return Some(finalize_same_line_plan(
            source,
            &[edit],
            sel,
            &[cursor.line],
            *cfg,
        ));
    }

    // Non-empty item: only fire when cursor is at or after the marker/checkbox end.
    if clamped_col < parsed.content_start_col {
        return None;
    }

    let next_prefix = next_continuation_prefix(&parsed, *cfg);
    let primary_edit = TextEdit {
        range: EditRange::collapsed(EditPosition::new(cursor.line, clamped_col)),
        new_text: format!("\n{next_prefix}"),
    };
    let next_cursor = EditPosition::new(cursor.line.saturating_add(1), utf16_len(&next_prefix));
    Some(finalize_inserted_line_plan(
        source,
        primary_edit,
        next_cursor,
        cursor.line,
        *cfg,
    ))
}

/// Handles `Ctrl+Enter` for Typst documents.
///
/// - Inside a Typst list (outside raw/math blocks): continues the list item below the current
///   line at end-of-line without splitting text after `cursor`, batching any renumbering.
/// - Outside a list: inserts `#pagebreak()\n` cleanly on its own line (`#pagebreak()\n` on a
///   blank line, or `\n\n#pagebreak()\n` at EOL on a non-empty line, avoiding glue onto prose).
#[must_use]
pub fn handle_smart_ctrl_enter(
    source: &str,
    cursor: EditPosition,
    cfg: &ListEditConfig,
) -> EditPlan {
    let lines = split_lines(source);
    let line_idx = u32_to_usize(cursor.line).min(lines.len().saturating_sub(1));
    let line_u32 = usize_to_u32(line_idx);
    let line_text = lines[line_idx].text;
    let eol_col = utf16_len(line_text);

    if !is_in_raw_or_math_block(source, line_u32)
        && let Some(parsed) = parse_list_line(line_text)
    {
        let next_prefix = next_continuation_prefix(&parsed, *cfg);
        let primary_edit = TextEdit {
            range: EditRange::collapsed(EditPosition::new(line_u32, eol_col)),
            new_text: format!("\n{next_prefix}"),
        };
        let next_cursor = EditPosition::new(line_u32.saturating_add(1), utf16_len(&next_prefix));
        return finalize_inserted_line_plan(source, primary_edit, next_cursor, line_u32, *cfg);
    }

    if line_text.trim().is_empty() {
        let edit = TextEdit {
            range: EditRange::new(
                EditPosition::new(line_u32, 0),
                EditPosition::new(line_u32, eol_col),
            ),
            new_text: "#pagebreak()\n".to_owned(),
        };
        EditPlan {
            edits: vec![edit],
            selections: vec![EditRange::collapsed(EditPosition::new(
                line_u32.saturating_add(1),
                0,
            ))],
        }
    } else {
        let edit = TextEdit {
            range: EditRange::collapsed(EditPosition::new(line_u32, eol_col)),
            new_text: "\n\n#pagebreak()\n".to_owned(),
        };
        EditPlan {
            edits: vec![edit],
            selections: vec![EditRange::collapsed(EditPosition::new(
                line_u32.saturating_add(3),
                0,
            ))],
        }
    }
}

/// Handles `Tab` (`outdent == false`) and `Shift+Tab` (`outdent == true`) on Typst list lines.
///
/// Returns `None` if the selections do not qualify for smart list indentation (e.g., cursor is
/// outside a Typst list line, inside a raw/math block, or for `Tab` with an empty caret after
/// the list marker). Supports both fixed `cfg.tab_size` indentation and `cfg.adaptive_indent`
/// alignment under the parent item's content column, batching ordered list renumbering into
/// the same [`EditPlan`].
#[must_use]
pub fn handle_smart_tab(
    source: &str,
    selections: &[EditRange],
    outdent: bool,
    cfg: &ListEditConfig,
) -> Option<EditPlan> {
    if selections.is_empty() {
        return None;
    }
    let lines = split_lines(source);
    let raw_or_math = scan_raw_and_math_lines(&lines, lines.len().saturating_sub(1));

    let mut target_lines: BTreeSet<usize> = BTreeSet::new();
    let clamped_sels: Vec<EditRange> = selections.iter().map(|&s| clamp_range(&lines, s)).collect();

    for sel in &clamped_sels {
        if sel.is_empty() {
            let line_idx = u32_to_usize(sel.start.line);
            if raw_or_math[line_idx] {
                return None;
            }
            let parsed = parse_list_line(lines[line_idx].text)?;
            if !outdent && sel.start.col > parsed.content_start_col {
                return None;
            }
            target_lines.insert(line_idx);
        } else {
            let start_line = u32_to_usize(sel.start.line);
            let mut end_line = u32_to_usize(sel.end.line);
            if sel.end.col == 0 && end_line > start_line {
                end_line -= 1;
            }
            let mut has_list_line = false;
            for line_idx in start_line..=end_line {
                if !raw_or_math[line_idx] && parse_list_line(lines[line_idx].text).is_some() {
                    has_list_line = true;
                    target_lines.insert(line_idx);
                }
            }
            if !has_list_line {
                return None;
            }
        }
    }

    if target_lines.is_empty() {
        return None;
    }

    let mut primary_edits = Vec::new();
    let mut out_sels = clamped_sels;
    let mut anchors = Vec::with_capacity(target_lines.len());

    for &line_idx in &target_lines {
        let line_text = lines[line_idx].text;
        let indent = leading_indent(line_text);
        let old_indent_col = byte_to_utf16_col(line_text, indent.len());
        let new_indent = if outdent {
            compute_outdent_prefix(&lines, &raw_or_math, line_idx, indent, *cfg)
        } else {
            compute_indent_prefix(&lines, &raw_or_math, line_idx, indent, *cfg)
        };
        let line_u32 = usize_to_u32(line_idx);
        anchors.push(line_u32);
        if new_indent != indent {
            let edit = TextEdit {
                range: EditRange::new(
                    EditPosition::new(line_u32, 0),
                    EditPosition::new(line_u32, old_indent_col),
                ),
                new_text: new_indent,
            };
            adjust_selections_for_single_line_edit(&mut out_sels, &edit);
            primary_edits.push(edit);
        }
    }

    Some(finalize_same_line_plan(
        source,
        &primary_edits,
        out_sels,
        &anchors,
        *cfg,
    ))
}

/// Handles `Backspace` on Typst list markers and task checkboxes.
///
/// - Immediately after `[ ] ` / `[x] ` / `[X] `: deletes the checkbox in a single step.
/// - Indented empty marker: outdents one level and renumbers.
/// - Root empty marker: clears the marker and renumbers.
/// - Otherwise returns `None` so standard backspace runs.
#[must_use]
pub fn handle_smart_backspace(
    source: &str,
    cursor: EditPosition,
    cfg: &ListEditConfig,
) -> Option<EditPlan> {
    let lines = split_lines(source);
    let line_idx = u32_to_usize(cursor.line);
    if line_idx >= lines.len() {
        return None;
    }
    let raw_or_math = scan_raw_and_math_lines(&lines, lines.len().saturating_sub(1));
    if raw_or_math[line_idx] {
        return None;
    }
    let line_text = lines[line_idx].text;
    let parsed = parse_list_line(line_text)?;
    let line_u16 = utf16_len(line_text);
    let clamped_col = cursor.col.min(line_u16);

    // Priority 1: Immediately after `[ ] ` / `[x] ` -> remove checkbox in one step.
    if parsed.has_checkbox && clamped_col == parsed.content_start_col {
        let edit = TextEdit {
            range: EditRange::new(
                EditPosition::new(cursor.line, parsed.marker_end_col),
                EditPosition::new(cursor.line, parsed.content_start_col),
            ),
            new_text: String::new(),
        };
        return Some(EditPlan {
            edits: vec![edit],
            selections: vec![EditRange::collapsed(EditPosition::new(
                cursor.line,
                parsed.marker_end_col,
            ))],
        });
    }

    // Priority 2: Empty marker with cursor at end of marker (no checkbox).
    if parsed.is_empty_item()
        && !parsed.has_checkbox
        && clamped_col >= parsed.content_start_col
        && clamped_col == line_u16
    {
        if parsed.indent_bytes > 0 {
            let new_indent =
                compute_outdent_prefix(&lines, &raw_or_math, line_idx, parsed.indent, *cfg);
            let edit = TextEdit {
                range: EditRange::new(
                    EditPosition::new(cursor.line, 0),
                    EditPosition::new(cursor.line, parsed.indent_col),
                ),
                new_text: new_indent.clone(),
            };
            let delta = i64::from(utf16_len(&new_indent)) - i64::from(parsed.indent_col);
            let new_col = i64_to_u32_clamped(i64::from(clamped_col) + delta);
            let sel = vec![EditRange::collapsed(EditPosition::new(
                cursor.line,
                new_col,
            ))];
            return Some(finalize_same_line_plan(
                source,
                &[edit],
                sel,
                &[cursor.line],
                *cfg,
            ));
        }

        let edit = TextEdit {
            range: EditRange::new(
                EditPosition::new(cursor.line, 0),
                EditPosition::new(cursor.line, line_u16),
            ),
            new_text: String::new(),
        };
        let sel = vec![EditRange::collapsed(EditPosition::new(cursor.line, 0))];
        return Some(finalize_same_line_plan(
            source,
            &[edit],
            sel,
            &[cursor.line],
            *cfg,
        ));
    }

    None
}

// =============================================================================
// Multi-Cursor Shift Tracker
// =============================================================================

/// Tracks cumulative line and UTF-16 column shifts across sequential non-overlapping edits
/// in ascending document order.
#[derive(Debug, Default)]
struct ShiftTracker {
    line_delta: i64,
    last_affected_orig_line: Option<u32>,
    col_delta_on_last_line: i64,
}

impl ShiftTracker {
    fn shift_position(&self, pos: EditPosition) -> EditPosition {
        let new_line = i64_to_u32_clamped(i64::from(pos.line) + self.line_delta);
        let new_col = if self.last_affected_orig_line == Some(pos.line) {
            i64_to_u32_clamped(i64::from(pos.col) + self.col_delta_on_last_line)
        } else {
            pos.col
        };
        EditPosition::new(new_line, new_col)
    }

    fn shift_range(&self, range: EditRange) -> EditRange {
        EditRange::new(
            self.shift_position(range.start),
            self.shift_position(range.end),
        )
    }

    fn record_edit(&mut self, edit: &TextEdit) {
        let start = edit.range.start;
        let end = edit.range.end;
        let removed_lines = i64::from(end.line) - i64::from(start.line);
        let added_lines = i64::try_from(edit.new_text.bytes().filter(|&b| b == b'\n').count())
            .unwrap_or(i64::MAX);

        let mapped_start_col = if self.last_affected_orig_line == Some(start.line) {
            i64::from(start.col) + self.col_delta_on_last_line
        } else {
            i64::from(start.col)
        };

        let tail_u16 = match edit.new_text.rsplit_once('\n') {
            Some((_, tail)) => i64::from(utf16_len(tail)),
            None => i64::from(utf16_len(&edit.new_text)),
        };

        let mapped_end_col = if added_lines == 0 {
            mapped_start_col + tail_u16
        } else {
            tail_u16
        };

        self.line_delta += added_lines - removed_lines;
        self.last_affected_orig_line = Some(end.line);
        self.col_delta_on_last_line = mapped_end_col - i64::from(end.col);
    }
}

// =============================================================================
// Inline Formatting Toggle & Math Wrapping
// =============================================================================

/// Toggles Typst inline formatting (`*bold*`, `_italic_`, `#underline[...]`, etc.) across one
/// or more cursor/selection ranges with accurate multi-cursor and multi-line UTF-16 tracking.
///
/// Supports:
/// - Unwrapping when the selected text starts with `start_pat` and ends with `end_pat`
///   (`len >= start_pat.len() + end_pat.len()`).
/// - Unwrapping when text immediately surrounding the selection (or word under caret) matches
///   `start_pat`..`end_pat`.
/// - Empty-pair unwrapping (`*|*` -> `|`, `#strike[|]` -> `|`).
/// - Delimiter-exit when an empty caret sits immediately before the closing delimiter of an
///   active wrap (`*foo|*` -> `*foo*|`, `#underline[foo|]` -> `#underline[foo]|`).
/// - Wrapping the selection, word under caret, or inserting an empty delimiter pair with the
///   caret centered.
#[must_use]
pub fn toggle_inline_wrap(
    source: &str,
    selections: &[EditRange],
    kind: InlineFormatKind,
) -> EditPlan {
    if selections.is_empty() {
        return EditPlan::default();
    }
    let lines = split_lines(source);
    let (start_pat, end_pat) = kind.delimiters();
    let start_u16 = utf16_len(start_pat);
    let end_u16 = utf16_len(end_pat);

    let mut indexed: Vec<(usize, EditRange)> = selections
        .iter()
        .enumerate()
        .map(|(i, &s)| (i, clamp_range(&lines, s)))
        .collect();
    indexed.sort_by_key(|&(_, r)| (r.start, r.end));

    let mut edits: Vec<TextEdit> = Vec::new();
    let mut final_sels: Vec<Option<EditRange>> = vec![None; selections.len()];
    let mut tracker = ShiftTracker::default();
    let mut last_edit_end: Option<EditPosition> = None;

    for (orig_idx, sel) in indexed {
        let (maybe_edit, local_sel) = compute_single_toggle(
            source, &lines, sel, kind, start_pat, end_pat, start_u16, end_u16,
        );

        // Guard against overlapping edits from overlapping input selections.
        if let Some(ref edit) = maybe_edit
            && let Some(prev_end) = last_edit_end
            && edit.range.start < prev_end
        {
            final_sels[orig_idx] = Some(tracker.shift_range(sel));
            continue;
        }

        let shifted_sel = tracker.shift_range(local_sel);
        final_sels[orig_idx] = Some(shifted_sel);

        if let Some(edit) = maybe_edit {
            last_edit_end = Some(edit.range.end);
            tracker.record_edit(&edit);
            edits.push(edit);
        }
    }

    EditPlan {
        edits,
        selections: final_sels
            .into_iter()
            .enumerate()
            .map(|(i, opt)| opt.unwrap_or(selections[i]))
            .collect(),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper bundling precomputed delimiter metrics"
)]
fn compute_single_toggle(
    source: &str,
    lines: &[LineSlice<'_>],
    sel: EditRange,
    kind: InlineFormatKind,
    start_pat: &str,
    end_pat: &str,
    start_u16: u32,
    end_u16: u32,
) -> (Option<TextEdit>, EditRange) {
    if sel.is_empty() {
        return compute_empty_caret_toggle(
            lines, sel.start, kind, start_pat, end_pat, start_u16, end_u16,
        );
    }

    let start_byte = pos_to_byte_offset(lines, sel.start);
    let end_byte = pos_to_byte_offset(lines, sel.end);
    let selected_text = &source[start_byte..end_byte];
    let single_line = sel.start.line == sel.end.line;

    // (a) Selected text itself starts with `start_pat` and ends with `end_pat`.
    if selected_text.len() >= start_pat.len() + end_pat.len()
        && selected_text.starts_with(start_pat)
        && selected_text.ends_with(end_pat)
    {
        let inner = &selected_text[start_pat.len()..selected_text.len() - end_pat.len()];
        let edit = TextEdit {
            range: sel,
            new_text: inner.to_owned(),
        };
        let new_end_col = if single_line {
            sel.end.col.saturating_sub(start_u16 + end_u16)
        } else {
            sel.end.col.saturating_sub(end_u16)
        };
        let new_sel = EditRange::new(sel.start, EditPosition::new(sel.end.line, new_end_col));
        return (Some(edit), new_sel);
    }

    // (b) Text immediately surrounding selection matches `start_pat`..`end_pat`.
    if source[..start_byte].ends_with(start_pat) && source[end_byte..].starts_with(end_pat) {
        let outer_start = EditPosition::new(sel.start.line, sel.start.col - start_u16);
        let outer_end = EditPosition::new(sel.end.line, sel.end.col + end_u16);
        let edit = TextEdit {
            range: EditRange::new(outer_start, outer_end),
            new_text: selected_text.to_owned(),
        };
        let new_end_col = if single_line {
            sel.end.col - start_u16
        } else {
            sel.end.col
        };
        let new_sel = EditRange::new(outer_start, EditPosition::new(sel.end.line, new_end_col));
        return (Some(edit), new_sel);
    }

    // (c) Wrap selection in `start_pat`..`end_pat`.
    let edit = TextEdit {
        range: sel,
        new_text: format!("{start_pat}{selected_text}{end_pat}"),
    };
    let new_start = EditPosition::new(sel.start.line, sel.start.col + start_u16);
    let new_end_col = if single_line {
        sel.end.col + start_u16
    } else {
        sel.end.col
    };
    let new_sel = EditRange::new(new_start, EditPosition::new(sel.end.line, new_end_col));
    (Some(edit), new_sel)
}

fn compute_empty_caret_toggle(
    lines: &[LineSlice<'_>],
    pos: EditPosition,
    kind: InlineFormatKind,
    start_pat: &str,
    end_pat: &str,
    start_u16: u32,
    end_u16: u32,
) -> (Option<TextEdit>, EditRange) {
    let line_text = lines[u32_to_usize(pos.line)].text;
    let byte_idx = utf16_col_to_byte(line_text, pos.col);
    let before = &line_text[..byte_idx];
    let after = &line_text[byte_idx..];

    // 1. Empty-pair unwrap: `*|*` -> `|`, `#strike[|]` -> `|`.
    if before.ends_with(start_pat) && after.starts_with(end_pat) {
        let start_col = pos.col - start_u16;
        let end_col = pos.col + end_u16;
        let edit = TextEdit {
            range: EditRange::new(
                EditPosition::new(pos.line, start_col),
                EditPosition::new(pos.line, end_col),
            ),
            new_text: String::new(),
        };
        return (
            Some(edit),
            EditRange::collapsed(EditPosition::new(pos.line, start_col)),
        );
    }

    // 2. Delimiter-exit: `*foo|*` -> `*foo*|`, `#underline[foo|]` -> `#underline[foo]|`.
    if after.starts_with(end_pat) && has_unclosed_opening_delimiter(before, start_pat, end_pat) {
        let exited = EditPosition::new(pos.line, pos.col + end_u16);
        return (None, EditRange::collapsed(exited));
    }

    // 3. Word under caret: unwrap if surrounded by `start_pat`..`end_pat`, else wrap word.
    if let Some((word_start, word_end)) = word_bounds_at(line_text, byte_idx, kind) {
        let word = &line_text[word_start..word_end];
        let word_start_col = byte_to_utf16_col(line_text, word_start);
        let word_end_col = byte_to_utf16_col(line_text, word_end);

        if line_text[..word_start].ends_with(start_pat)
            && line_text[word_end..].starts_with(end_pat)
        {
            let outer_start = EditPosition::new(pos.line, word_start_col - start_u16);
            let outer_end = EditPosition::new(pos.line, word_end_col + end_u16);
            let edit = TextEdit {
                range: EditRange::new(outer_start, outer_end),
                new_text: word.to_owned(),
            };
            let new_caret = EditPosition::new(pos.line, pos.col - start_u16);
            return (Some(edit), EditRange::collapsed(new_caret));
        }

        let edit = TextEdit {
            range: EditRange::new(
                EditPosition::new(pos.line, word_start_col),
                EditPosition::new(pos.line, word_end_col),
            ),
            new_text: format!("{start_pat}{word}{end_pat}"),
        };
        let new_caret = EditPosition::new(pos.line, pos.col + start_u16);
        return (Some(edit), EditRange::collapsed(new_caret));
    }

    // 4. Empty caret not on a word: open an empty delimiter pair with caret centered.
    let edit = TextEdit {
        range: EditRange::collapsed(pos),
        new_text: format!("{start_pat}{end_pat}"),
    };
    let centered = EditPosition::new(pos.line, pos.col + start_u16);
    (Some(edit), EditRange::collapsed(centered))
}

fn has_unclosed_opening_delimiter(before: &str, start_pat: &str, end_pat: &str) -> bool {
    if start_pat == end_pat {
        // Symmetric delimiter (`*`, `_`, `` ` ``, `$`): odd count in `before` means currently inside.
        let mut count = 0usize;
        let mut rest = before;
        while let Some(idx) = rest.find(start_pat) {
            // Skip escaped delimiters like `\*` or `\$`.
            let preceding_bs = rest[..idx]
                .bytes()
                .rev()
                .take_while(|&b| b == b'\\')
                .count();
            if preceding_bs % 2 == 0 {
                count += 1;
            }
            rest = &rest[idx + start_pat.len()..];
        }
        count % 2 == 1
    } else {
        // Asymmetric function wrapper (`#underline[`, etc. closed by `]`):
        // check the last `start_pat` in `before` has not already been closed by `]`.
        let Some(open_idx) = before.rfind(start_pat) else {
            return false;
        };
        let inside = &before[open_idx + start_pat.len()..];
        let mut depth = 0i32;
        for ch in inside.chars() {
            if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
        }
        depth == 0
    }
}

fn is_word_char(ch: char, kind: InlineFormatKind) -> bool {
    if ch.is_alphanumeric() {
        return true;
    }
    // Keep `_` part of identifier words except when toggling `_italic_`.
    ch == '_' && kind != InlineFormatKind::Italic
}

fn word_bounds_at(line: &str, byte_idx: usize, kind: InlineFormatKind) -> Option<(usize, usize)> {
    let mut start = byte_idx;
    for (idx, ch) in line[..byte_idx].char_indices().rev() {
        if is_word_char(ch, kind) {
            start = idx;
        } else {
            break;
        }
    }
    let mut end = byte_idx;
    for (rel_idx, ch) in line[byte_idx..].char_indices() {
        if is_word_char(ch, kind) {
            end = byte_idx + rel_idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if start < end {
        Some((start, end))
    } else {
        None
    }
}

/// Wraps each selection in inline math `$...$`, or opens `$$` with the caret centered for empty
/// selections, tracking multi-cursor and multi-line UTF-16 shifts accurately.
#[must_use]
pub fn wrap_inline_math(source: &str, selections: &[EditRange]) -> EditPlan {
    if selections.is_empty() {
        return EditPlan::default();
    }
    let lines = split_lines(source);

    let mut indexed: Vec<(usize, EditRange)> = selections
        .iter()
        .enumerate()
        .map(|(i, &s)| (i, clamp_range(&lines, s)))
        .collect();
    indexed.sort_by_key(|&(_, r)| (r.start, r.end));

    let mut edits = Vec::with_capacity(selections.len());
    let mut final_sels: Vec<Option<EditRange>> = vec![None; selections.len()];
    let mut tracker = ShiftTracker::default();
    let mut last_edit_end: Option<EditPosition> = None;

    for (orig_idx, sel) in indexed {
        if let Some(prev_end) = last_edit_end
            && sel.start < prev_end
        {
            final_sels[orig_idx] = Some(tracker.shift_range(sel));
            continue;
        }

        let (edit, local_sel) = if sel.is_empty() {
            let edit = TextEdit {
                range: sel,
                new_text: "$$".to_owned(),
            };
            let centered = EditPosition::new(sel.start.line, sel.start.col + 1);
            (edit, EditRange::collapsed(centered))
        } else {
            let start_byte = pos_to_byte_offset(&lines, sel.start);
            let end_byte = pos_to_byte_offset(&lines, sel.end);
            let selected = &source[start_byte..end_byte];
            let edit = TextEdit {
                range: sel,
                new_text: format!("${selected}$"),
            };
            let single_line = sel.start.line == sel.end.line;
            let new_start = EditPosition::new(sel.start.line, sel.start.col + 1);
            let new_end_col = if single_line {
                sel.end.col + 1
            } else {
                sel.end.col
            };
            (
                edit,
                EditRange::new(new_start, EditPosition::new(sel.end.line, new_end_col)),
            )
        };

        final_sels[orig_idx] = Some(tracker.shift_range(local_sel));
        last_edit_end = Some(edit.range.end);
        tracker.record_edit(&edit);
        edits.push(edit);
    }

    EditPlan {
        edits,
        selections: final_sels
            .into_iter()
            .enumerate()
            .map(|(i, opt)| opt.unwrap_or(selections[i]))
            .collect(),
    }
}

// =============================================================================
// Heading Level Adjustment, List Cycling & Matrix Snippet
// =============================================================================

/// Adjusts Typst heading levels (`=` through `======`) across all lines covered by `selections`
/// by `delta`, clamping cleanly to `0..=6` (where `0` removes the heading prefix).
#[must_use]
pub fn adjust_heading_level(source: &str, selections: &[EditRange], delta: i32) -> EditPlan {
    if selections.is_empty() {
        return EditPlan::default();
    }
    let lines = split_lines(source);
    let mut out_sels: Vec<EditRange> = selections.iter().map(|&s| clamp_range(&lines, s)).collect();
    if delta == 0 {
        return EditPlan {
            edits: Vec::new(),
            selections: out_sels,
        };
    }

    let target_lines = collect_selected_lines(&out_sels);
    let mut edits = Vec::new();

    for line_idx in target_lines {
        let line_text = lines[line_idx].text;
        let line_u32 = usize_to_u32(line_idx);
        let indent = leading_indent(line_text);
        let indent_col = byte_to_utf16_col(line_text, indent.len());

        let (current_level, prefix_end_col) = match parse_typst_heading(line_text) {
            Some(h) => (
                i32::try_from(h.level).unwrap_or(MAX_HEADING_LEVEL),
                h.prefix_end_col,
            ),
            None => (0, indent_col),
        };
        let new_level = current_level
            .saturating_add(delta)
            .clamp(0, MAX_HEADING_LEVEL);
        if new_level == current_level {
            continue;
        }

        let edit = if current_level == 0 {
            let new_prefix = format!("{} ", "=".repeat(usize::try_from(new_level).unwrap_or(0)));
            TextEdit {
                range: EditRange::collapsed(EditPosition::new(line_u32, indent_col)),
                new_text: new_prefix,
            }
        } else if new_level == 0 {
            TextEdit {
                range: EditRange::new(
                    EditPosition::new(line_u32, indent_col),
                    EditPosition::new(line_u32, prefix_end_col),
                ),
                new_text: String::new(),
            }
        } else {
            let eq_end_col = indent_col.saturating_add(u32::try_from(current_level).unwrap_or(0));
            TextEdit {
                range: EditRange::new(
                    EditPosition::new(line_u32, indent_col),
                    EditPosition::new(line_u32, eq_end_col),
                ),
                new_text: "=".repeat(usize::try_from(new_level).unwrap_or(0)),
            }
        };

        adjust_selections_for_single_line_edit(&mut out_sels, &edit);
        edits.push(edit);
    }

    EditPlan {
        edits,
        selections: out_sels,
    }
}

/// Cycles Typst list markers on all lines covered by `selections` through
/// `plain -> -  -> +  -> 1.  -> plain` (preserving indentation) and batches ordered list
/// renumbering into the same [`EditPlan`].
#[must_use]
pub fn cycle_typst_list(source: &str, selections: &[EditRange], cfg: &ListEditConfig) -> EditPlan {
    if selections.is_empty() {
        return EditPlan::default();
    }
    let lines = split_lines(source);
    let mut out_sels: Vec<EditRange> = selections.iter().map(|&s| clamp_range(&lines, s)).collect();
    let target_lines = collect_selected_lines(&out_sels);

    let mut primary_edits = Vec::with_capacity(target_lines.len());
    let mut anchors = Vec::with_capacity(target_lines.len());

    for line_idx in target_lines {
        let line_text = lines[line_idx].text;
        let line_u32 = usize_to_u32(line_idx);
        anchors.push(line_u32);

        let edit = match parse_list_line(line_text) {
            None => {
                // plain -> `- `
                let indent = leading_indent(line_text);
                let indent_col = byte_to_utf16_col(line_text, indent.len());
                TextEdit {
                    range: EditRange::collapsed(EditPosition::new(line_u32, indent_col)),
                    new_text: "- ".to_owned(),
                }
            }
            Some(parsed) => match parsed.kind {
                ListKind::Bullet => {
                    // `- ` -> `+ `
                    TextEdit {
                        range: EditRange::new(
                            EditPosition::new(line_u32, parsed.indent_col),
                            EditPosition::new(line_u32, parsed.marker_end_col),
                        ),
                        new_text: "+ ".to_owned(),
                    }
                }
                ListKind::PlusEnum => {
                    // `+ ` -> `1. `
                    TextEdit {
                        range: EditRange::new(
                            EditPosition::new(line_u32, parsed.indent_col),
                            EditPosition::new(line_u32, parsed.marker_end_col),
                        ),
                        new_text: "1. ".to_owned(),
                    }
                }
                ListKind::NumberedEnum { .. } | ListKind::Term { .. } => {
                    // `1. ` (or term) -> plain
                    TextEdit {
                        range: EditRange::new(
                            EditPosition::new(line_u32, parsed.indent_col),
                            EditPosition::new(line_u32, parsed.marker_end_col),
                        ),
                        new_text: String::new(),
                    }
                }
            },
        };

        adjust_selections_for_single_line_edit(&mut out_sels, &edit);
        primary_edits.push(edit);
    }

    finalize_same_line_plan(source, &primary_edits, out_sels, &anchors, *cfg)
}

fn collect_selected_lines(selections: &[EditRange]) -> BTreeSet<usize> {
    let mut lines = BTreeSet::new();
    for sel in selections {
        let start = u32_to_usize(sel.start.line);
        let mut end = u32_to_usize(sel.end.line);
        if !sel.is_empty() && sel.end.col == 0 && end > start {
            end -= 1;
        }
        for l in start..=end {
            lines.insert(l);
        }
    }
    lines
}

/// Generates a Typst `mat(...)` snippet with numbered tab-stop placeholders, clamping both
/// `rows` and `cols` to `1..=12`.
///
/// For example, `generate_typst_matrix_snippet(2, 2)` produces:
///
/// ```text
/// mat(
///   ${1:0}, ${2:0};
///   ${3:0}, ${4:0}
/// )$0
/// ```
#[must_use]
pub fn generate_typst_matrix_snippet(rows: usize, cols: usize) -> String {
    let r = rows.clamp(MIN_MATRIX_DIM, MAX_MATRIX_DIM);
    let c = cols.clamp(MIN_MATRIX_DIM, MAX_MATRIX_DIM);
    let mut out = String::with_capacity(r * c * 10 + 16);
    out.push_str("mat(\n");
    let mut tab_idx = 1usize;
    for row in 0..r {
        out.push_str("  ");
        for col in 0..c {
            if col > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "${{{tab_idx}:0}}");
            tab_idx += 1;
        }
        if row + 1 < r {
            out.push_str(";\n");
        } else {
            out.push('\n');
        }
    }
    out.push_str(")$0");
    out
}

// =============================================================================
// Comprehensive Unit Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(line: u32, col: u32) -> EditPosition {
        EditPosition::new(line, col)
    }

    fn range(sl: u32, sc: u32, el: u32, ec: u32) -> EditRange {
        EditRange::new(pos(sl, sc), pos(el, ec))
    }

    fn caret(line: u32, col: u32) -> EditRange {
        EditRange::collapsed(pos(line, col))
    }

    fn assert_non_overlapping(edits: &[TextEdit]) {
        let mut sorted: Vec<EditRange> = edits.iter().map(|e| e.range.normalized()).collect();
        sorted.sort_by_key(|r| (r.start, r.end));
        for pair in sorted.windows(2) {
            assert!(
                pair[0].end <= pair[1].start,
                "overlapping edits detected: {:?} and {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    fn slice_at_range(doc: &str, r: EditRange) -> String {
        let lines = split_lines(doc);
        let s = pos_to_byte_offset(&lines, r.start);
        let e = pos_to_byte_offset(&lines, r.end);
        doc[s..e].to_owned()
    }

    // -------------------------------------------------------------------------
    // InlineFormatKind::delimiters
    // -------------------------------------------------------------------------

    #[test]
    fn inline_format_delimiters_match_typst_spec() {
        assert_eq!(InlineFormatKind::Bold.delimiters(), ("*", "*"));
        assert_eq!(InlineFormatKind::Italic.delimiters(), ("_", "_"));
        assert_eq!(
            InlineFormatKind::Underline.delimiters(),
            ("#underline[", "]")
        );
        assert_eq!(
            InlineFormatKind::Highlight.delimiters(),
            ("#highlight[", "]")
        );
        assert_eq!(
            InlineFormatKind::Strikethrough.delimiters(),
            ("#strike[", "]")
        );
        assert_eq!(InlineFormatKind::Superscript.delimiters(), ("#super[", "]"));
        assert_eq!(InlineFormatKind::Subscript.delimiters(), ("#sub[", "]"));
        assert_eq!(InlineFormatKind::InlineCode.delimiters(), ("`", "`"));
        assert_eq!(InlineFormatKind::InlineMath.delimiters(), ("$", "$"));
    }

    // -------------------------------------------------------------------------
    // is_typst_list_line (Bug #1: rejects Markdown `* ` and `1) `)
    // -------------------------------------------------------------------------

    #[test]
    fn recognizes_only_genuine_typst_list_markers() {
        assert!(is_typst_list_line("- bullet"));
        assert!(is_typst_list_line("  - indented bullet"));
        assert!(is_typst_list_line("- "));
        assert!(is_typst_list_line("- [ ] unchecked"));
        assert!(is_typst_list_line("- [x] checked"));
        assert!(is_typst_list_line("- [X] checked upper"));
        assert!(is_typst_list_line("+ auto enum"));
        assert!(is_typst_list_line("+ "));
        assert!(is_typst_list_line("+ [ ] auto task"));
        assert!(is_typst_list_line("1. numbered"));
        assert!(is_typst_list_line("42.  aligned numbered"));
        assert!(is_typst_list_line("1. [x] numbered task"));
        assert!(is_typst_list_line("/ Term: description"));
        assert!(is_typst_list_line("  / Multi Word Term: desc"));
        assert!(is_typst_list_line("/ Term: "));
        assert!(is_typst_list_line("/ Term:"));
        assert!(is_typst_list_line("/ "));

        // Rejects Markdown-only markers and non-lists:
        assert!(!is_typst_list_line("* bold not bullet"));
        assert!(!is_typst_list_line("  * nested markdown bullet"));
        assert!(!is_typst_list_line("1) markdown paren enum"));
        assert!(!is_typst_list_line("-no-space"));
        assert!(!is_typst_list_line("+no-space"));
        assert!(!is_typst_list_line("1.no-space"));
        assert!(!is_typst_list_line("3.14 pi"));
        assert!(!is_typst_list_line("---"));
        assert!(!is_typst_list_line("--"));
        assert!(!is_typst_list_line("// comment: not term"));
        assert!(!is_typst_list_line("/* block: not term */"));
        assert!(!is_typst_list_line("/ no colon here"));
        assert!(!is_typst_list_line("/ foo:bar"));
        assert!(!is_typst_list_line("= Heading"));
        assert!(!is_typst_list_line("#let x = 1"));
        assert!(!is_typst_list_line(""));
    }

    // -------------------------------------------------------------------------
    // is_in_raw_or_math_block (Bug #5: raw fences & multi-line math guards)
    // -------------------------------------------------------------------------

    #[test]
    fn detects_raw_code_fences_and_multiline_math_blocks() {
        let src = "\
- outside before
```rust
- inside raw
```
- between blocks
$
  - minus inside math
  + plus inside math
$
- outside after";

        assert!(!is_in_raw_or_math_block(src, 0));
        assert!(is_in_raw_or_math_block(src, 1));
        assert!(is_in_raw_or_math_block(src, 2));
        assert!(!is_in_raw_or_math_block(src, 3));
        assert!(!is_in_raw_or_math_block(src, 4));
        assert!(is_in_raw_or_math_block(src, 5));
        assert!(is_in_raw_or_math_block(src, 6));
        assert!(is_in_raw_or_math_block(src, 7));
        assert!(!is_in_raw_or_math_block(src, 8));
        assert!(!is_in_raw_or_math_block(src, 9));
    }

    #[test]
    fn raw_and_math_guard_handles_escapes_inline_code_comments_and_nested_fences() {
        let src = "\
- price is \\$50
- inline math $a + b$ ok
- inline code `$` ok
// $ comment does not open math
// ``` comment does not open raw
````typ
```
- still inside 4-backtick raw
````
- back outside
$ a + b
  + c $
- outside after inline-closed math";

        assert!(!is_in_raw_or_math_block(src, 0));
        assert!(!is_in_raw_or_math_block(src, 1));
        assert!(!is_in_raw_or_math_block(src, 2));
        assert!(!is_in_raw_or_math_block(src, 3));
        assert!(!is_in_raw_or_math_block(src, 4));
        assert!(is_in_raw_or_math_block(src, 5));
        assert!(is_in_raw_or_math_block(src, 6));
        assert!(is_in_raw_or_math_block(src, 7));
        assert!(!is_in_raw_or_math_block(src, 8));
        assert!(!is_in_raw_or_math_block(src, 9));
        assert!(is_in_raw_or_math_block(src, 10));
        assert!(is_in_raw_or_math_block(src, 11));
        assert!(!is_in_raw_or_math_block(src, 12));
    }

    // -------------------------------------------------------------------------
    // handle_smart_enter
    // -------------------------------------------------------------------------

    #[test]
    fn smart_enter_guards_raw_math_and_non_list_lines() {
        let cfg = ListEditConfig::default();
        assert!(handle_smart_enter("plain text", pos(0, 10), &cfg).is_none());
        assert!(handle_smart_enter("* bold*", pos(0, 7), &cfg).is_none());
        assert!(handle_smart_enter("1) md", pos(0, 5), &cfg).is_none());

        let in_raw = "```sh\n- flag\n```";
        assert!(handle_smart_enter(in_raw, pos(1, 6), &cfg).is_none());

        let in_math = "$\n+ x\n$";
        assert!(handle_smart_enter(in_math, pos(1, 3), &cfg).is_none());
    }

    #[test]
    fn smart_enter_continues_bullet_plus_term_and_resets_checkbox() {
        let cfg = ListEditConfig::default();

        // Bullet
        let p = handle_smart_enter("- hello", pos(0, 7), &cfg).unwrap();
        assert_eq!(p.apply("- hello"), "- hello\n- ");
        assert_eq!(p.selections, vec![caret(1, 2)]);

        // Mid-line split
        let p = handle_smart_enter("- hello world", pos(0, 7), &cfg).unwrap();
        assert_eq!(p.apply("- hello world"), "- hello\n-  world");
        assert_eq!(p.selections, vec![caret(1, 2)]);

        // Plus auto-enum
        let p = handle_smart_enter("+ item", pos(0, 6), &cfg).unwrap();
        assert_eq!(p.apply("+ item"), "+ item\n+ ");
        assert_eq!(p.selections, vec![caret(1, 2)]);

        // Checkbox resets `[x] ` to `[ ] `
        let p = handle_smart_enter("- [x] done", pos(0, 10), &cfg).unwrap();
        assert_eq!(p.apply("- [x] done"), "- [x] done\n- [ ] ");
        assert_eq!(p.selections, vec![caret(1, 6)]);

        // Term list continues with `/ `, then exits on second Enter
        let p = handle_smart_enter("/ Term: definition", pos(0, 18), &cfg).unwrap();
        let after = p.apply("/ Term: definition");
        assert_eq!(after, "/ Term: definition\n/ ");
        assert_eq!(p.selections, vec![caret(1, 2)]);

        let p2 = handle_smart_enter(&after, pos(1, 2), &cfg).unwrap();
        assert_eq!(p2.apply(&after), "/ Term: definition\n");
        assert_eq!(p2.selections, vec![caret(1, 0)]);
    }

    #[test]
    fn smart_enter_batches_renumbering_and_aligns_trailing_spaces() {
        let cfg = ListEditConfig::default();
        let src = "1. First\n2. Second\n3. Third";
        let plan = handle_smart_enter(src, pos(0, 8), &cfg).unwrap();
        assert_non_overlapping(&plan.edits);
        assert_eq!(plan.apply(src), "1. First\n2. \n3. Second\n4. Third");
        assert_eq!(plan.selections, vec![caret(1, 3)]);

        // Aligns trailing spaces when transitioning from 9.  (2 spaces) to 10. (1 space)
        let aligned_src = "9.  Ninth";
        let cfg_no_renum = ListEditConfig {
            auto_renumber: false,
            ..cfg
        };
        let plan_aligned = handle_smart_enter(aligned_src, pos(0, 9), &cfg_no_renum).unwrap();
        assert_eq!(plan_aligned.apply(aligned_src), "9.  Ninth\n10. ");
        assert_eq!(plan_aligned.selections, vec![caret(1, 4)]);

        // Respects OrderedMarker::Plus
        let cfg_plus = ListEditConfig {
            ordered_marker: OrderedMarker::Plus,
            ..cfg
        };
        let plan_plus = handle_smart_enter(src, pos(0, 8), &cfg_plus).unwrap();
        assert_eq!(plan_plus.apply(src), "1. First\n+ \n2. Second\n3. Third");
        assert_eq!(plan_plus.selections, vec![caret(1, 2)]);
    }

    #[test]
    fn smart_enter_empty_root_exits_and_empty_indented_outdents_with_renumbering() {
        let cfg = ListEditConfig::default();

        // Empty root deletes marker and renumbers remaining items
        let src_root = "1. First\n2. \n3. Third";
        let plan_root = handle_smart_enter(src_root, pos(1, 3), &cfg).unwrap();
        assert_non_overlapping(&plan_root.edits);
        assert_eq!(plan_root.apply(src_root), "1. First\n\n2. Third");
        assert_eq!(plan_root.selections, vec![caret(1, 0)]);

        // Empty indented item outdents one level and renumbers outer + sublist
        let src_ind = "1. Outer\n  1. \n  2. Sub\n2. Next";
        let plan_ind = handle_smart_enter(src_ind, pos(1, 5), &cfg).unwrap();
        assert_non_overlapping(&plan_ind.edits);
        assert_eq!(plan_ind.apply(src_ind), "1. Outer\n2. \n  1. Sub\n3. Next");
        assert_eq!(plan_ind.selections, vec![caret(1, 3)]);
    }

    // -------------------------------------------------------------------------
    // handle_smart_ctrl_enter (Bug #4: pagebreak glue fix + EOL list continuation)
    // -------------------------------------------------------------------------

    #[test]
    fn smart_ctrl_enter_continues_list_below_without_splitting() {
        let cfg = ListEditConfig::default();
        let src = "1. Alpha Beta\n2. Gamma";
        // Cursor is in the middle of "Alpha Beta" (col 5), NOT at EOL!
        let plan = handle_smart_ctrl_enter(src, pos(0, 5), &cfg);
        assert_non_overlapping(&plan.edits);
        assert_eq!(plan.apply(src), "1. Alpha Beta\n2. \n3. Gamma");
        assert_eq!(plan.selections, vec![caret(1, 3)]);
    }

    #[test]
    fn smart_ctrl_enter_inserts_clean_pagebreak_without_glue() {
        let cfg = ListEditConfig::default();

        // Non-empty prose line: inserts `\n\n#pagebreak()\n` at EOL even if cursor is mid-line
        let src = "Hello Typst world";
        let plan = handle_smart_ctrl_enter(src, pos(0, 5), &cfg);
        assert_eq!(plan.apply(src), "Hello Typst world\n\n#pagebreak()\n");
        assert_eq!(plan.selections, vec![caret(3, 0)]);

        // Blank line: inserts `#pagebreak()\n` directly
        let blank = "Line 1\n   \nLine 3";
        let plan_blank = handle_smart_ctrl_enter(blank, pos(1, 1), &cfg);
        assert_eq!(plan_blank.apply(blank), "Line 1\n#pagebreak()\n\nLine 3");
        assert_eq!(plan_blank.selections, vec![caret(2, 0)]);
    }

    // -------------------------------------------------------------------------
    // handle_smart_tab
    // -------------------------------------------------------------------------

    #[test]
    fn smart_tab_activation_fixed_indent_adaptive_indent_and_outdent() {
        let cfg = ListEditConfig::default();

        // Tab with caret AFTER marker text returns None (normal tab)
        let src = "1. First\n2. Second\n3. Third";
        assert!(handle_smart_tab(src, &[caret(1, 5)], false, &cfg).is_none());

        // Tab at end of marker indents by tab_size=2 and renumbers atomically
        let plan = handle_smart_tab(src, &[caret(1, 3)], false, &cfg).unwrap();
        assert_non_overlapping(&plan.edits);
        assert_eq!(plan.apply(src), "1. First\n  1. Second\n2. Third");
        assert_eq!(plan.selections, vec![caret(1, 5)]);

        // Shift+Tab (outdent=true) works even when cursor is mid-text!
        let indented = "1. First\n  1. Second\n2. Third";
        let plan_out = handle_smart_tab(indented, &[caret(1, 8)], true, &cfg).unwrap();
        assert_non_overlapping(&plan_out.edits);
        assert_eq!(plan_out.apply(indented), "1. First\n2. Second\n3. Third");
        assert_eq!(plan_out.selections, vec![caret(1, 6)]);

        // Adaptive indent aligns under parent item's content column (`10. ` -> col 4!)
        let cfg_adapt = ListEditConfig {
            adaptive_indent: true,
            auto_renumber: false,
            ..cfg
        };
        let src_adapt = "10. Parent\n11. Child";
        let plan_adapt = handle_smart_tab(src_adapt, &[caret(1, 4)], false, &cfg_adapt).unwrap();
        assert_eq!(plan_adapt.apply(src_adapt), "10. Parent\n    11. Child");
        assert_eq!(plan_adapt.selections, vec![caret(1, 8)]);

        // Adaptive outdent snaps back to parent indent (0)
        let nested_adapt = "10. Parent\n    11. Child";
        let plan_adapt_out =
            handle_smart_tab(nested_adapt, &[caret(1, 8)], true, &cfg_adapt).unwrap();
        assert_eq!(plan_adapt_out.apply(nested_adapt), "10. Parent\n11. Child");
        assert_eq!(plan_adapt_out.selections, vec![caret(1, 4)]);
    }

    // -------------------------------------------------------------------------
    // handle_smart_backspace
    // -------------------------------------------------------------------------

    #[test]
    fn smart_backspace_checkbox_outdent_and_root_clear() {
        let cfg = ListEditConfig::default();

        // Immediately after `[x] ` deletes checkbox in one step (even with text after)
        let cb_src = "- [x] Buy milk";
        let p_cb = handle_smart_backspace(cb_src, pos(0, 6), &cfg).unwrap();
        assert_eq!(p_cb.apply(cb_src), "- Buy milk");
        assert_eq!(p_cb.selections, vec![caret(0, 2)]);

        // Immediately after `[ ] ` on empty checkbox deletes checkbox first
        let cb_empty = "- [ ] ";
        let p_cb2 = handle_smart_backspace(cb_empty, pos(0, 6), &cfg).unwrap();
        assert_eq!(p_cb2.apply(cb_empty), "- ");
        assert_eq!(p_cb2.selections, vec![caret(0, 2)]);

        // Indented empty marker outdents + renumbers
        let ind_src = "1. A\n  1. \n  2. Sub\n2. B";
        let p_ind = handle_smart_backspace(ind_src, pos(1, 5), &cfg).unwrap();
        assert_non_overlapping(&p_ind.edits);
        assert_eq!(p_ind.apply(ind_src), "1. A\n2. \n  1. Sub\n3. B");
        assert_eq!(p_ind.selections, vec![caret(1, 3)]);

        // Root empty marker clears + renumbers
        let root_src = "1. \n2. Second\n3. Third";
        let p_root = handle_smart_backspace(root_src, pos(0, 3), &cfg).unwrap();
        assert_non_overlapping(&p_root.edits);
        assert_eq!(p_root.apply(root_src), "\n1. Second\n2. Third");
        assert_eq!(p_root.selections, vec![caret(0, 0)]);

        // Mid-content backspace returns None
        assert!(handle_smart_backspace("- hello", pos(0, 4), &cfg).is_none());
    }

    // -------------------------------------------------------------------------
    // renumber_ordered_lists (Bug #2 & #3: single-pass, `#let` ok, `=` stops)
    // -------------------------------------------------------------------------

    #[test]
    fn renumber_crosses_typst_hash_calls_and_stops_at_typst_headings() {
        let cfg = ListEditConfig::default();
        let src = "\
1. First
#let x = 10
#emph[note]
5. Second
  1. Sub A
  9. Sub B
8. Third
= Next Section
4. Separate first
7. Separate second";

        let edits = renumber_ordered_lists(src, 0, &cfg);
        assert_non_overlapping(&edits);
        let applied = apply_text_edits(src, &edits);
        assert_eq!(
            applied,
            "\
1. First
#let x = 10
#emph[note]
2. Second
  1. Sub A
  2. Sub B
3. Third
= Next Section
4. Separate first
7. Separate second"
        );

        // Renumbering inside the second section stops at `= Next Section` above
        let edits_sec2 = renumber_ordered_lists(src, 8, &cfg);
        assert_eq!(
            apply_text_edits(src, &edits_sec2),
            "\
1. First
#let x = 10
#emph[note]
5. Second
  1. Sub A
  9. Sub B
8. Third
= Next Section
1. Separate first
2. Separate second"
        );

        // OrderedMarker::Plus disables numeric renumbering
        let cfg_plus = ListEditConfig {
            ordered_marker: OrderedMarker::Plus,
            ..cfg
        };
        assert!(renumber_ordered_lists(src, 0, &cfg_plus).is_empty());
    }

    // -------------------------------------------------------------------------
    // toggle_inline_wrap (Bug #6 & #7: unwrap, asymmetric, delimiter-exit, UTF-16 multi-cursor)
    // -------------------------------------------------------------------------

    #[test]
    fn toggle_inline_wrap_roundtrips_symmetric_and_asymmetric_delimiters() {
        // Bold: wrap selection -> unwrap via surrounding delimiters
        let src = "hello world";
        let p1 = toggle_inline_wrap(src, &[range(0, 0, 0, 5)], InlineFormatKind::Bold);
        let d1 = p1.apply(src);
        assert_eq!(d1, "*hello* world");
        assert_eq!(p1.selections, vec![range(0, 1, 0, 6)]);

        let p2 = toggle_inline_wrap(&d1, &p1.selections, InlineFormatKind::Bold);
        assert_eq!(p2.apply(&d1), "hello world");
        assert_eq!(p2.selections, vec![range(0, 0, 0, 5)]);

        // Unwrap when delimiters ARE included in the selection
        let p3 = toggle_inline_wrap(&d1, &[range(0, 0, 0, 7)], InlineFormatKind::Bold);
        assert_eq!(p3.apply(&d1), "hello world");
        assert_eq!(p3.selections, vec![range(0, 0, 0, 5)]);

        // Underline (`#underline[...]`): wrap -> unwrap on second press
        let u1 = toggle_inline_wrap(src, &[range(0, 6, 0, 11)], InlineFormatKind::Underline);
        let ud1 = u1.apply(src);
        assert_eq!(ud1, "hello #underline[world]");
        assert_eq!(u1.selections, vec![range(0, 17, 0, 22)]);

        let u2 = toggle_inline_wrap(&ud1, &u1.selections, InlineFormatKind::Underline);
        assert_eq!(u2.apply(&ud1), "hello world");
        assert_eq!(u2.selections, vec![range(0, 6, 0, 11)]);

        // Caret inside word wraps & unwraps cleanly for both `*word*` and `#underline[word]`
        let w1 = toggle_inline_wrap("word", &[caret(0, 2)], InlineFormatKind::Underline);
        let wd1 = w1.apply("word");
        assert_eq!(wd1, "#underline[word]");
        assert_eq!(w1.selections, vec![caret(0, 13)]);

        let w2 = toggle_inline_wrap(&wd1, &w1.selections, InlineFormatKind::Underline);
        assert_eq!(w2.apply(&wd1), "word");
        assert_eq!(w2.selections, vec![caret(0, 2)]);
    }

    #[test]
    fn toggle_inline_wrap_delimiter_exit_and_empty_pair_unwrap() {
        // Empty pair unwrap: `*|*` -> `|`
        let p = toggle_inline_wrap("**", &[caret(0, 1)], InlineFormatKind::Bold);
        assert_eq!(p.apply("**"), "");
        assert_eq!(p.selections, vec![caret(0, 0)]);

        // Empty pair unwrap: `#strike[|]` -> `|`
        let p = toggle_inline_wrap("#strike[]", &[caret(0, 8)], InlineFormatKind::Strikethrough);
        assert_eq!(p.apply("#strike[]"), "");
        assert_eq!(p.selections, vec![caret(0, 0)]);

        // Delimiter exit: `*foo|*` -> `*foo*|`
        let p = toggle_inline_wrap("*foo*", &[caret(0, 4)], InlineFormatKind::Bold);
        assert!(p.edits.is_empty());
        assert_eq!(p.selections, vec![caret(0, 5)]);

        // Delimiter exit: `#underline[foo|]` -> `#underline[foo]|`
        let p = toggle_inline_wrap(
            "#underline[foo]",
            &[caret(0, 14)],
            InlineFormatKind::Underline,
        );
        assert!(p.edits.is_empty());
        assert_eq!(p.selections, vec![caret(0, 15)]);
    }

    #[test]
    fn toggle_inline_wrap_multicursor_and_multiline_utf16_shifts() {
        // Emoji `🚀` is 2 UTF-16 code units (4 UTF-8 bytes); `∑` is 1 UTF-16 unit (3 UTF-8 bytes).
        // Columns: `🚀` (0..2), ` ` (2..3), `a` (3..4), ` ` (4..5), `∑` (5..6), ` ` (6..7), `b` (7..8)
        let src = "🚀 a ∑ b";
        let sels = [range(0, 3, 0, 4), range(0, 7, 0, 8)];
        let plan = toggle_inline_wrap(src, &sels, InlineFormatKind::Underline);
        assert_non_overlapping(&plan.edits);
        let out = plan.apply(src);
        assert_eq!(out, "🚀 #underline[a] ∑ #underline[b]");
        assert_eq!(slice_at_range(&out, plan.selections[0]), "a");
        assert_eq!(slice_at_range(&out, plan.selections[1]), "b");

        // Second press unwraps BOTH cursors accurately back to original!
        let plan2 = toggle_inline_wrap(&out, &plan.selections, InlineFormatKind::Underline);
        assert_eq!(plan2.apply(&out), src);
        assert_eq!(plan2.selections, sels);

        // Multi-line selection + second cursor on the ending line
        let ml = "alpha\nbeta gamma";
        let ml_sels = [range(0, 0, 1, 4), range(1, 5, 1, 10)];
        let ml_plan = toggle_inline_wrap(ml, &ml_sels, InlineFormatKind::Bold);
        assert_non_overlapping(&ml_plan.edits);
        let ml_out = ml_plan.apply(ml);
        assert_eq!(ml_out, "*alpha\nbeta* *gamma*");
        assert_eq!(
            slice_at_range(&ml_out, ml_plan.selections[0]),
            "alpha\nbeta"
        );
        assert_eq!(slice_at_range(&ml_out, ml_plan.selections[1]), "gamma");

        // Round-trip unwrap multi-line + same-line second cursor
        let ml_plan2 = toggle_inline_wrap(&ml_out, &ml_plan.selections, InlineFormatKind::Bold);
        assert_eq!(ml_plan2.apply(&ml_out), ml);
        assert_eq!(ml_plan2.selections, ml_sels);
    }

    // -------------------------------------------------------------------------
    // adjust_heading_level
    // -------------------------------------------------------------------------

    #[test]
    fn adjust_heading_level_increments_decrements_clamps_multicursor() {
        let src = "Title\n== Sub\n====== Max";
        let sels = [caret(0, 2), caret(1, 4), caret(2, 8)];

        let inc = adjust_heading_level(src, &sels, 1);
        assert_non_overlapping(&inc.edits);
        assert_eq!(inc.apply(src), "= Title\n=== Sub\n====== Max");
        assert_eq!(inc.selections, vec![caret(0, 4), caret(1, 5), caret(2, 8)]);

        let dec = adjust_heading_level(
            "= Title\n=== Sub\nPlain",
            &[caret(0, 4), caret(1, 5), caret(2, 2)],
            -1,
        );
        assert_non_overlapping(&dec.edits);
        assert_eq!(dec.apply("= Title\n=== Sub\nPlain"), "Title\n== Sub\nPlain");
        assert_eq!(dec.selections, vec![caret(0, 2), caret(1, 4), caret(2, 2)]);
    }

    // -------------------------------------------------------------------------
    // cycle_typst_list
    // -------------------------------------------------------------------------

    #[test]
    fn cycle_typst_list_full_cycle_preserves_indent_and_renumbers() {
        let cfg = ListEditConfig::default();
        let src = "  alpha\n  beta";
        let sel = [range(0, 0, 1, 6)];

        // plain -> `- `
        let c1 = cycle_typst_list(src, &sel, &cfg);
        let d1 = c1.apply(src);
        assert_eq!(d1, "  - alpha\n  - beta");

        // `- ` -> `+ `
        let c2 = cycle_typst_list(&d1, &c1.selections, &cfg);
        let d2 = c2.apply(&d1);
        assert_eq!(d2, "  + alpha\n  + beta");

        // `+ ` -> `1. ` (renumbered to `1. `, `2. ` atomically!)
        let c3 = cycle_typst_list(&d2, &c2.selections, &cfg);
        let d3 = c3.apply(&d2);
        assert_eq!(d3, "  1. alpha\n  2. beta");

        // `1. ` -> plain
        let c4 = cycle_typst_list(&d3, &c3.selections, &cfg);
        let d4 = c4.apply(&d3);
        assert_eq!(d4, src);
    }

    // -------------------------------------------------------------------------
    // generate_typst_matrix_snippet
    // -------------------------------------------------------------------------

    #[test]
    fn matrix_snippet_formats_and_clamps_dimensions() {
        assert_eq!(
            generate_typst_matrix_snippet(2, 2),
            "mat(\n  ${1:0}, ${2:0};\n  ${3:0}, ${4:0}\n)$0"
        );
        assert_eq!(generate_typst_matrix_snippet(0, 0), "mat(\n  ${1:0}\n)$0");
        let max_mat = generate_typst_matrix_snippet(99, 99);
        assert!(max_mat.contains("${144:0}"));
        assert!(!max_mat.contains("${145:0}"));
        assert!(max_mat.ends_with("\n)$0"));
    }

    // -------------------------------------------------------------------------
    // wrap_inline_math
    // -------------------------------------------------------------------------

    #[test]
    fn wrap_inline_math_wraps_selections_and_opens_empty_pairs_multicursor() {
        // Empty caret opens `$$` with caret centered
        let p_empty = wrap_inline_math("Let ", &[caret(0, 4)]);
        assert_eq!(p_empty.apply("Let "), "Let $$");
        assert_eq!(p_empty.selections, vec![caret(0, 5)]);

        // Multi-cursor selections with UTF-16 astral char `𝕏` (2 UTF-16 units)
        let src = "𝕏 + y and z";
        // `𝕏 + y` is cols 0..6, `z` is cols 11..12
        let p_multi = wrap_inline_math(src, &[range(0, 0, 0, 6), range(0, 11, 0, 12)]);
        assert_non_overlapping(&p_multi.edits);
        let out = p_multi.apply(src);
        assert_eq!(out, "$𝕏 + y$ and $z$");
        assert_eq!(slice_at_range(&out, p_multi.selections[0]), "𝕏 + y");
        assert_eq!(slice_at_range(&out, p_multi.selections[1]), "z");
    }

    // -------------------------------------------------------------------------
    // Additional Edge-Case Coverage
    // -------------------------------------------------------------------------

    #[test]
    fn toggle_inline_wrap_covers_all_nine_kinds_italic_underscore_and_reversed_sels() {
        let all_kinds = [
            InlineFormatKind::Bold,
            InlineFormatKind::Italic,
            InlineFormatKind::Underline,
            InlineFormatKind::Highlight,
            InlineFormatKind::Strikethrough,
            InlineFormatKind::Superscript,
            InlineFormatKind::Subscript,
            InlineFormatKind::InlineCode,
            InlineFormatKind::InlineMath,
        ];
        for kind in all_kinds {
            let (open, close) = kind.delimiters();
            // Reversed selection (start > end) still wraps & unwraps cleanly.
            let p1 = toggle_inline_wrap("typst", &[range(0, 5, 0, 0)], kind);
            let wrapped = p1.apply("typst");
            assert_eq!(wrapped, format!("{open}typst{close}"));

            let p2 = toggle_inline_wrap(&wrapped, &p1.selections, kind);
            assert_eq!(p2.apply(&wrapped), "typst");
            assert_eq!(p2.selections, vec![range(0, 0, 0, 5)]);
        }

        // Italic `_word_` unwraps cleanly when caret is inside the word.
        let p_it = toggle_inline_wrap("_word_", &[caret(0, 3)], InlineFormatKind::Italic);
        assert_eq!(p_it.apply("_word_"), "word");
        assert_eq!(p_it.selections, vec![caret(0, 2)]);

        // Unsorted multi-cursor selections preserve caller selection order.
        let src = "one two";
        let unsorted = [range(0, 4, 0, 7), range(0, 0, 0, 3)];
        let p = toggle_inline_wrap(src, &unsorted, InlineFormatKind::Bold);
        let out = p.apply(src);
        assert_eq!(out, "*one* *two*");
        assert_eq!(slice_at_range(&out, p.selections[0]), "two");
        assert_eq!(slice_at_range(&out, p.selections[1]), "one");
    }

    #[test]
    fn handles_crlf_empty_doc_out_of_bounds_and_nested_mixed_lists() {
        let cfg = ListEditConfig::default();

        // CRLF renumbering preserves `\r\n` endings.
        let crlf = "1. First\r\n5. Second\r\n9. Third";
        let edits = renumber_ordered_lists(crlf, 0, &cfg);
        assert_eq!(
            apply_text_edits(crlf, &edits),
            "1. First\r\n2. Second\r\n3. Third"
        );

        // Nested bullet inside ordered list does not break outer numbering.
        let mixed = "1. Outer 1\n  - Bullet A\n  - Bullet B\n4. Outer 2";
        let mixed_edits = renumber_ordered_lists(mixed, 0, &cfg);
        assert_eq!(
            apply_text_edits(mixed, &mixed_edits),
            "1. Outer 1\n  - Bullet A\n  - Bullet B\n2. Outer 2"
        );

        // Entering inside a misnumbered list (`9. Ninth\n10. Tenth`) atomically fixes all lines.
        let mis = "9. Ninth\n10. Tenth";
        let plan_mis = handle_smart_enter(mis, pos(0, 8), &cfg).unwrap();
        assert_non_overlapping(&plan_mis.edits);
        assert_eq!(plan_mis.apply(mis), "1. Ninth\n2. \n3. Tenth");
        assert_eq!(plan_mis.selections, vec![caret(1, 3)]);

        // Empty document and out-of-bounds positions never panic.
        assert!(!is_in_raw_or_math_block("", 5));
        assert!(handle_smart_enter("", pos(5, 10), &cfg).is_none());
        assert!(handle_smart_backspace("", pos(5, 10), &cfg).is_none());
        assert!(handle_smart_tab("", &[caret(5, 10)], false, &cfg).is_none());
        assert_eq!(
            handle_smart_ctrl_enter("", pos(0, 0), &cfg).apply(""),
            "#pagebreak()\n"
        );
        assert!(renumber_ordered_lists("", 0, &cfg).is_empty());
    }
}
