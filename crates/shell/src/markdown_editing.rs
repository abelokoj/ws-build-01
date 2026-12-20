//! Pure-Rust Markdown & shared document formatting and smart-editing engine.
//!
//! Provides first-class Markdown writing shortcuts (`Ctrl+B`, `Ctrl+I`, `Ctrl+U`, `Ctrl+Shift+H`,
//! `Ctrl+E`, `Ctrl+M`, `Alt+Shift+*`, `Ctrl+Alt+1..6`, smart `Enter`, `Ctrl+Enter`, `Tab`,
//! `Shift+Tab`, `Backspace`, and ordered list renumbering) plus shared block/link helpers for both
//! Markdown and Typst documents.
//!
//! Every [`EditPlan`] emits strictly non-overlapping original-document `(line, utf16_col)`
//! [`TextEdit`]s and post-edit [`EditRange`] selections so callers can apply them as one atomic
//! undo transaction via `apply_doc_edit_plan`.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use ecclesia_typst::editing::{
    EditPlan, EditPosition, EditRange, InlineFormatKind, ListEditConfig, TextEdit,
};

/// Maximum heading depth for both Markdown (`######`) and Typst (`======`).
const MAX_HEADING_LEVEL: u8 = 6;

// =============================================================================
// Document Line & UTF-16 Helpers
// =============================================================================

#[derive(Debug, Clone, Copy)]
struct LineSpan<'a> {
    text: &'a str,
    start_byte: usize,
}

fn split_lines(source: &str) -> Vec<LineSpan<'_>> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for part in source.split('\n') {
        let trimmed = part.strip_suffix('\r').unwrap_or(part);
        lines.push(LineSpan {
            text: trimmed,
            start_byte: start,
        });
        start += part.len() + 1;
    }
    if lines.is_empty() {
        lines.push(LineSpan {
            text: "",
            start_byte: 0,
        });
    }
    lines
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

fn utf16_col_to_byte(line: &str, col: u32) -> usize {
    let mut u16_acc = 0u32;
    for (idx, ch) in line.char_indices() {
        if u16_acc >= col {
            return idx;
        }
        u16_acc += ch.len_utf16() as u32;
    }
    line.len()
}

fn byte_to_utf16_col(line: &str, byte_offset: usize) -> u32 {
    let clamped = byte_offset.min(line.len());
    let mut boundary = clamped;
    while boundary > 0 && !line.is_char_boundary(boundary) {
        boundary -= 1;
    }
    utf16_len(&line[..boundary])
}

fn pos_to_byte(source: &str, lines: &[LineSpan<'_>], pos: EditPosition) -> usize {
    let idx = (pos.line as usize).min(lines.len().saturating_sub(1));
    let span = lines[idx];
    let col_byte = utf16_col_to_byte(span.text, pos.col);
    (span.start_byte + col_byte).min(source.len())
}

fn byte_to_pos(source: &str, byte_offset: usize) -> EditPosition {
    let clamped = byte_offset.min(source.len());
    let mut boundary = clamped;
    while boundary > 0 && !source.is_char_boundary(boundary) {
        boundary -= 1;
    }
    let prefix = &source[..boundary];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let col = utf16_len(&prefix[line_start..]);
    EditPosition::new(line, col)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

fn word_bounds_at_byte(line: &str, byte_col: usize) -> Option<(usize, usize)> {
    let clamped = byte_col.min(line.len());
    let mut start = clamped;
    while start > 0 {
        let prev = line[..start].chars().next_back()?;
        if is_word_char(prev) {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    let mut end = clamped;
    while end < line.len() {
        let next = line[end..].chars().next()?;
        if is_word_char(next) {
            end += next.len_utf8();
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

fn is_http_url(candidate: &str) -> bool {
    let trimmed = candidate.trim();
    (trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://"))
        || (trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://"))
}

fn in_markdown_code_fence(lines: &[LineSpan<'_>], target_line: usize) -> bool {
    let mut in_fence = false;
    let mut fence_char = '`';
    for (idx, span) in lines.iter().enumerate() {
        if idx >= target_line {
            break;
        }
        let trimmed = span.text.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let ch = trimmed.chars().next().unwrap_or('`');
            if !in_fence {
                in_fence = true;
                fence_char = ch;
            } else if ch == fence_char {
                in_fence = false;
            }
        }
    }
    in_fence
}

fn selected_line_indices(lines: &[LineSpan<'_>], selections: &[EditRange]) -> Vec<usize> {
    let mut out = BTreeSet::new();
    let max_line = lines.len().saturating_sub(1);
    for raw in selections {
        let sel = raw.normalized();
        let start = (sel.start.line as usize).min(max_line);
        let mut end = (sel.end.line as usize).min(max_line);
        if end > start && sel.end.col == 0 {
            end -= 1;
        }
        for line in start..=end {
            out.insert(line);
        }
    }
    if out.is_empty() {
        out.insert(0);
    }
    out.into_iter().collect()
}

/// Applies byte-ordered non-overlapping replacements and builds an [`EditPlan`] with exact
/// post-edit selection coordinates.
fn build_plan_from_byte_ops(
    source: &str,
    mut ops: Vec<(usize, usize, String, usize, usize)>,
) -> EditPlan {
    // Each op is `(orig_start, orig_end, replacement, sel_rel_start, sel_rel_end)` where
    // `sel_rel_*` are byte offsets relative to the start of `replacement`.
    ops.sort_by_key(|o| (o.0, o.1));

    // Filter out any overlapping entries defensively.
    let mut clean = Vec::with_capacity(ops.len());
    let mut last_end = 0usize;
    for op in ops {
        if op.0 >= last_end {
            last_end = op.1;
            clean.push(op);
        }
    }

    let mut edits = Vec::with_capacity(clean.len());
    let mut post_doc = String::with_capacity(source.len() + 32);
    let mut post_sel_bytes = Vec::with_capacity(clean.len());
    let mut cursor = 0usize;

    for (orig_start, orig_end, replacement, rel_s, rel_e) in clean {
        edits.push(TextEdit {
            range: EditRange::new(
                byte_to_pos(source, orig_start),
                byte_to_pos(source, orig_end),
            ),
            new_text: replacement.clone(),
        });
        post_doc.push_str(&source[cursor..orig_start]);
        let post_start = post_doc.len();
        post_doc.push_str(&replacement);
        post_sel_bytes.push((post_start + rel_s, post_start + rel_e));
        cursor = orig_end;
    }
    post_doc.push_str(&source[cursor..]);

    let selections = post_sel_bytes
        .into_iter()
        .map(|(s, e)| EditRange::new(byte_to_pos(&post_doc, s), byte_to_pos(&post_doc, e)))
        .collect();

    EditPlan { edits, selections }
}

// =============================================================================
// 1. Markdown Inline Formatting (Bold, Italic, Underline, Highlight, Strike, Code, Math, Sup/Sub)
// =============================================================================

fn markdown_delimiters(kind: InlineFormatKind, inner: &str) -> (&'static str, &'static str) {
    match kind {
        InlineFormatKind::Bold => ("**", "**"),
        InlineFormatKind::Italic => ("*", "*"),
        InlineFormatKind::Underline => ("<u>", "</u>"),
        InlineFormatKind::Highlight => ("==", "=="),
        InlineFormatKind::Strikethrough => ("~~", "~~"),
        InlineFormatKind::Superscript => ("<sup>", "</sup>"),
        InlineFormatKind::Subscript => ("<sub>", "</sub>"),
        InlineFormatKind::InlineCode => {
            if inner.contains('`') {
                ("`` ", " ``")
            } else {
                ("`", "`")
            }
        }
        InlineFormatKind::InlineMath => ("$", "$"),
    }
}

fn has_surrounding_delimiters(
    source: &str,
    start: usize,
    end: usize,
    open: &str,
    close: &str,
    kind: InlineFormatKind,
) -> bool {
    if start < open.len() || end + close.len() > source.len() {
        return false;
    }
    if !source.is_char_boundary(start - open.len()) || !source.is_char_boundary(end + close.len()) {
        return false;
    }
    let before_matches = &source[start - open.len()..start] == open;
    let after_matches = &source[end..end + close.len()] == close;
    if !before_matches || !after_matches {
        return false;
    }
    // For single `*` italic, do not mistakenly unwrap `**bold**`!
    if kind == InlineFormatKind::Italic {
        let extra_before = start >= 2 && source.as_bytes()[start - 2] == b'*';
        let extra_after = end + 1 < source.len() && source.as_bytes()[end + 1] == b'*';
        if extra_before && extra_after {
            return false;
        }
    }
    true
}

fn is_self_wrapped(inner: &str, open: &str, close: &str, kind: InlineFormatKind) -> bool {
    if inner.len() < open.len() + close.len() {
        return false;
    }
    if !inner.starts_with(open) || !inner.ends_with(close) {
        return false;
    }
    if kind == InlineFormatKind::Italic
        && inner.starts_with("**")
        && inner.ends_with("**")
        && !inner.starts_with("***")
    {
        return false;
    }
    true
}

/// Toggles Markdown inline formatting (`**bold**`, `*italic*`, `<u>underline</u>`, `==highlight==`,
/// `~~strike~~`, `` `code` ``, `$math$`, `<sup>sup</sup>`, `<sub>sub</sub>`) across all selections.
#[must_use]
pub fn toggle_markdown_inline(
    source: &str,
    selections: &[EditRange],
    kind: InlineFormatKind,
) -> EditPlan {
    let lines = split_lines(source);
    let mut ops = Vec::with_capacity(selections.len().max(1));

    for raw in selections {
        let sel = raw.normalized();
        let mut start = pos_to_byte(source, &lines, sel.start);
        let mut end = pos_to_byte(source, &lines, sel.end);

        // Collapsed caret: expand to the word under cursor if present.
        let collapsed = start == end;
        if collapsed {
            let line_idx = (sel.start.line as usize).min(lines.len().saturating_sub(1));
            let line = lines[line_idx];
            let rel = start.saturating_sub(line.start_byte);
            if let Some((ws, we)) = word_bounds_at_byte(line.text, rel) {
                start = line.start_byte + ws;
                end = line.start_byte + we;
            }
        }

        let inner = &source[start..end];
        let (open, close) = markdown_delimiters(kind, inner);

        // Case A: delimiters immediately surround `[start, end)`.
        if has_surrounding_delimiters(source, start, end, open, close, kind) {
            let repl = inner.to_owned();
            let repl_len = repl.len();
            let (rs, re) = if collapsed {
                let caret_rel = pos_to_byte(source, &lines, sel.start).saturating_sub(start);
                let c = caret_rel.min(repl_len);
                (c, c)
            } else {
                (0, repl_len)
            };
            ops.push((start - open.len(), end + close.len(), repl, rs, re));
            continue;
        }

        // Case B: selection itself begins with `open` and ends with `close`.
        if !inner.is_empty() && is_self_wrapped(inner, open, close, kind) {
            let unwrapped = inner[open.len()..inner.len() - close.len()].to_owned();
            let len = unwrapped.len();
            ops.push((start, end, unwrapped, 0, len));
            continue;
        }

        // Case C: wrap selection (or insert empty pair with caret inside).
        let repl = format!("{open}{inner}{close}");
        let sel_s = open.len();
        let sel_e = open.len() + inner.len();
        ops.push((start, end, repl, sel_s, sel_e));
    }

    build_plan_from_byte_ops(source, ops)
}

// =============================================================================
// 2. Links, Display Math, Code Blocks, Horizontal Rules, Blockquotes & Checkboxes
// =============================================================================

/// Inserts or wraps a link in Markdown (`[text](url)`) or Typst (`#link("url")[text]`).
#[must_use]
pub fn insert_or_wrap_link(source: &str, selections: &[EditRange], is_typst: bool) -> EditPlan {
    let lines = split_lines(source);
    let mut ops = Vec::with_capacity(selections.len().max(1));

    for raw in selections {
        let sel = raw.normalized();
        let start = pos_to_byte(source, &lines, sel.start);
        let end = pos_to_byte(source, &lines, sel.end);
        let selected = &source[start..end];

        let (repl, rel_s, rel_e) = if is_typst {
            if selected.is_empty() {
                let text = "#link(\"https://\")[text]".to_owned();
                let s = "#link(\"".len();
                let e = s + "https://".len();
                (text, s, e)
            } else if is_http_url(selected) {
                let url = selected.trim();
                let text = format!("#link(\"{url}\")[text]");
                let s = text.len() - "text]".len();
                let e = s + "text".len();
                (text, s, e)
            } else {
                let text = format!("#link(\"https://\")[{selected}]");
                let s = "#link(\"".len();
                let e = s + "https://".len();
                (text, s, e)
            }
        } else if selected.is_empty() {
            let text = "[text](https://)".to_owned();
            (text, 1, 5)
        } else if is_http_url(selected) {
            let url = selected.trim();
            let text = format!("[text]({url})");
            (text, 1, 5)
        } else {
            let text = format!("[{selected}](https://)");
            let s = selected.len() + 3;
            let e = s + "https://".len();
            (text, s, e)
        };
        ops.push((start, end, repl, rel_s, rel_e));
    }

    build_plan_from_byte_ops(source, ops)
}

/// Inserts or toggles a display math block (`$$\n...\n$$` in Markdown, `$\n  ...\n$` in Typst).
#[must_use]
pub fn toggle_display_math(source: &str, selections: &[EditRange], is_typst: bool) -> EditPlan {
    let lines = split_lines(source);
    let mut ops = Vec::with_capacity(selections.len().max(1));

    for raw in selections {
        let sel = raw.normalized();
        let start = pos_to_byte(source, &lines, sel.start);
        let end = pos_to_byte(source, &lines, sel.end);
        let selected = &source[start..end];

        if is_typst {
            if selected.starts_with("$ ") && selected.ends_with(" $") && selected.len() >= 4 {
                let unwrapped = selected[2..selected.len() - 2].to_owned();
                let len = unwrapped.len();
                ops.push((start, end, unwrapped, 0, len));
            } else if selected.is_empty() {
                let repl = "$\n  \n$".to_owned();
                ops.push((start, end, repl, 4, 4));
            } else {
                let repl = format!("$\n  {selected}\n$");
                ops.push((start, end, repl, 4, 4 + selected.len()));
            }
        } else if selected.starts_with("$$") && selected.ends_with("$$") && selected.len() >= 4 {
            let inner = selected[2..selected.len() - 2].trim().to_owned();
            let len = inner.len();
            ops.push((start, end, inner, 0, len));
        } else if selected.is_empty() {
            let repl = "$$\n\n$$".to_owned();
            ops.push((start, end, repl, 3, 3));
        } else {
            let repl = format!("$$\n{selected}\n$$");
            ops.push((start, end, repl, 3, 3 + selected.len()));
        }
    }

    build_plan_from_byte_ops(source, ops)
}

/// Inserts or toggles a triple-backtick fenced code block (shared by Markdown and Typst).
#[must_use]
pub fn toggle_code_block(source: &str, selections: &[EditRange]) -> EditPlan {
    let lines = split_lines(source);
    let mut ops = Vec::with_capacity(selections.len().max(1));

    for raw in selections {
        let sel = raw.normalized();
        let start = pos_to_byte(source, &lines, sel.start);
        let end = pos_to_byte(source, &lines, sel.end);
        let selected = &source[start..end];

        if selected.starts_with("```") && selected.ends_with("```") && selected.len() >= 6 {
            let after_open = selected.find('\n').map_or(3, |i| i + 1);
            let before_close = selected.len() - 3;
            let body = selected[after_open..before_close]
                .strip_suffix('\n')
                .unwrap_or(&selected[after_open..before_close])
                .to_owned();
            let len = body.len();
            ops.push((start, end, body, 0, len));
        } else if selected.is_empty() {
            let repl = "```\n\n```".to_owned();
            // Place caret right after opening ``` so the user can type a language tag or press Enter.
            ops.push((start, end, repl, 3, 3));
        } else {
            let repl = format!("```\n{selected}\n```");
            ops.push((start, end, repl, 4, 4 + selected.len()));
        }
    }

    build_plan_from_byte_ops(source, ops)
}

/// Inserts a horizontal rule (`---` in Markdown, `#line(length: 100%)` in Typst).
#[must_use]
pub fn insert_horizontal_rule(source: &str, selections: &[EditRange], is_typst: bool) -> EditPlan {
    let lines = split_lines(source);
    let rule = if is_typst {
        "#line(length: 100%)"
    } else {
        "---"
    };
    let mut ops = Vec::with_capacity(selections.len().max(1));

    for raw in selections {
        let sel = raw.normalized();
        let start = pos_to_byte(source, &lines, sel.start);
        let end = pos_to_byte(source, &lines, sel.end);
        let needs_leading_nl = start > 0 && source.as_bytes()[start - 1] != b'\n';
        let repl = if needs_leading_nl {
            format!("\n{rule}\n")
        } else {
            format!("{rule}\n")
        };
        let end_rel = repl.len();
        ops.push((start, end, repl, end_rel, end_rel));
    }

    build_plan_from_byte_ops(source, ops)
}

/// Toggles blockquotes (`> ` per line in Markdown, `#quote[...]` in Typst).
#[must_use]
pub fn toggle_blockquote(source: &str, selections: &[EditRange], is_typst: bool) -> EditPlan {
    let lines = split_lines(source);
    if is_typst {
        let mut ops = Vec::with_capacity(selections.len().max(1));
        for raw in selections {
            let sel = raw.normalized();
            let mut start = pos_to_byte(source, &lines, sel.start);
            let mut end = pos_to_byte(source, &lines, sel.end);
            if start == end {
                let line_idx = (sel.start.line as usize).min(lines.len().saturating_sub(1));
                let span = lines[line_idx];
                start = span.start_byte;
                end = span.start_byte + span.text.len();
            }
            let selected = &source[start..end];
            if let Some(inner) = selected
                .strip_prefix("#quote[")
                .and_then(|s| s.strip_suffix(']'))
            {
                let repl = inner.to_owned();
                let len = repl.len();
                ops.push((start, end, repl, 0, len));
            } else {
                let repl = format!("#quote[{selected}]");
                let s = "#quote[".len();
                ops.push((start, end, repl, s, s + selected.len()));
            }
        }
        return build_plan_from_byte_ops(source, ops);
    }

    let line_indices = selected_line_indices(&lines, selections);
    let all_quoted = line_indices.iter().all(|&idx| {
        let t = lines[idx].text.trim_start();
        t.is_empty() || t.starts_with('>')
    });

    let mut ops = Vec::with_capacity(line_indices.len());
    for idx in line_indices {
        let span = lines[idx];
        let new_line = if all_quoted {
            let trimmed = span.text.trim_start();
            let indent_len = span.text.len() - trimmed.len();
            let indent = &span.text[..indent_len];
            if let Some(rest) = trimmed.strip_prefix("> ") {
                format!("{indent}{rest}")
            } else if let Some(rest) = trimmed.strip_prefix('>') {
                format!("{indent}{rest}")
            } else {
                span.text.to_owned()
            }
        } else if span.text.is_empty() {
            "> ".to_owned()
        } else {
            format!("> {}", span.text)
        };
        let end_rel = new_line.len();
        ops.push((
            span.start_byte,
            span.start_byte + span.text.len(),
            new_line,
            end_rel,
            end_rel,
        ));
    }
    build_plan_from_byte_ops(source, ops)
}

/// Toggles a task list checkbox on every touched line (shared by Markdown and Typst):
/// - `- [ ] item` → `- [x] item`
/// - `- [x] item` → `- [ ] item`
/// - `- item` / `* item` / `1. item` → `- [ ] item` / `* [ ] item` / `1. [ ] item`
/// - `item` → `- [ ] item`
#[must_use]
pub fn toggle_task_checkbox(source: &str, selections: &[EditRange]) -> EditPlan {
    let lines = split_lines(source);
    let line_indices = selected_line_indices(&lines, selections);
    let mut ops = Vec::with_capacity(line_indices.len());

    for idx in line_indices {
        let span = lines[idx];
        let new_line = toggle_task_checkbox_line(span.text);
        let end_rel = new_line.len();
        ops.push((
            span.start_byte,
            span.start_byte + span.text.len(),
            new_line,
            end_rel,
            end_rel,
        ));
    }

    build_plan_from_byte_ops(source, ops)
}

fn toggle_task_checkbox_line(line: &str) -> String {
    let indent_len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];

    if let Some((marker, body)) = parse_list_prefix(rest) {
        if let Some(after) = body.strip_prefix("[ ] ") {
            return format!("{indent}{marker}[x] {after}");
        }
        if body == "[ ]" {
            return format!("{indent}{marker}[x]");
        }
        if let Some(after) = body
            .strip_prefix("[x] ")
            .or_else(|| body.strip_prefix("[X] "))
        {
            return format!("{indent}{marker}[ ] {after}");
        }
        if body == "[x]" || body == "[X]" {
            return format!("{indent}{marker}[ ]");
        }
        return format!("{indent}{marker}[ ] {body}");
    }

    format!("{indent}- [ ] {rest}")
}

// =============================================================================
// 3. Headings (`#`..`######` in Markdown, `=`..`======` in Typst) & List Cycling
// =============================================================================

fn parse_heading_line(line: &str, marker: char) -> (usize, usize, &str) {
    let indent_len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &line[indent_len..];
    let count = rest.chars().take_while(|&c| c == marker).count();
    if count > 0 && count <= MAX_HEADING_LEVEL as usize {
        let after = &rest[count * marker.len_utf8()..];
        if after.is_empty() {
            return (indent_len, count, "");
        }
        if let Some(body) = after.strip_prefix(' ') {
            return (indent_len, count, body);
        }
    }
    (indent_len, 0, rest)
}

/// Adjusts ATX Markdown heading depth by `delta` (`+1` promotes/adds `#`, `-1` removes `#`).
#[must_use]
pub fn adjust_markdown_heading_level(
    source: &str,
    selections: &[EditRange],
    delta: i32,
) -> EditPlan {
    let lines = split_lines(source);
    let line_indices = selected_line_indices(&lines, selections);
    let mut ops = Vec::with_capacity(line_indices.len());

    for idx in line_indices {
        let span = lines[idx];
        let (indent_len, current, body) = parse_heading_line(span.text, '#');
        let next_level = (current as i32 + delta).clamp(0, i32::from(MAX_HEADING_LEVEL)) as usize;
        let indent = &span.text[..indent_len];
        let new_line = if next_level == 0 {
            format!("{indent}{body}")
        } else {
            let hashes = "#".repeat(next_level);
            format!("{indent}{hashes} {body}")
        };
        let end_rel = new_line.len();
        ops.push((
            span.start_byte,
            span.start_byte + span.text.len(),
            new_line,
            end_rel,
            end_rel,
        ));
    }

    build_plan_from_byte_ops(source, ops)
}

/// Sets heading level `1..=6` (or toggles back to plain paragraph if already at `level`) for
/// either Markdown (`#`..`######`) or Typst (`=`..`======`).
#[must_use]
pub fn set_heading_level(
    source: &str,
    selections: &[EditRange],
    level: u8,
    is_typst: bool,
) -> EditPlan {
    let target = level.clamp(1, MAX_HEADING_LEVEL) as usize;
    let marker = if is_typst { '=' } else { '#' };
    let lines = split_lines(source);
    let line_indices = selected_line_indices(&lines, selections);
    let mut ops = Vec::with_capacity(line_indices.len());

    for idx in line_indices {
        let span = lines[idx];
        let (indent_len, current, body) = parse_heading_line(span.text, marker);
        let indent = &span.text[..indent_len];
        let new_line = if current == target {
            format!("{indent}{body}")
        } else {
            let prefix = marker.to_string().repeat(target);
            format!("{indent}{prefix} {body}")
        };
        let end_rel = new_line.len();
        ops.push((
            span.start_byte,
            span.start_byte + span.text.len(),
            new_line,
            end_rel,
            end_rel,
        ));
    }

    build_plan_from_byte_ops(source, ops)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MdListKind {
    None,
    Bullet,
    Ordered,
    Task,
}

fn parse_list_prefix(rest: &str) -> Option<(&str, &str)> {
    let bytes = rest.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if matches!(bytes[0], b'-' | b'*' | b'+') && bytes.len() >= 2 && bytes[1] == b' ' {
        return Some((&rest[..2], &rest[2..]));
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0
        && digits + 1 < bytes.len()
        && matches!(bytes[digits], b'.' | b')')
        && bytes[digits + 1] == b' '
    {
        return Some((&rest[..digits + 2], &rest[digits + 2..]));
    }
    None
}

fn strip_markdown_list(rest: &str) -> (MdListKind, &str) {
    let Some((marker, body)) = parse_list_prefix(rest) else {
        return (MdListKind::None, rest);
    };
    if let Some(after_box) = body
        .strip_prefix("[ ] ")
        .or_else(|| body.strip_prefix("[x] "))
        .or_else(|| body.strip_prefix("[X] "))
    {
        return (MdListKind::Task, after_box);
    }
    if body == "[ ]" || body == "[x]" || body == "[X]" {
        return (MdListKind::Task, "");
    }
    if marker.as_bytes()[0].is_ascii_digit() {
        (MdListKind::Ordered, body)
    } else {
        (MdListKind::Bullet, body)
    }
}

/// Cycles Markdown lines through `plain` → `- ` (bullet) → `1. ` (ordered) → `- [ ] ` (task) → `plain`.
#[must_use]
pub fn cycle_markdown_list(source: &str, selections: &[EditRange]) -> EditPlan {
    let lines = split_lines(source);
    let line_indices = selected_line_indices(&lines, selections);
    let first_kind = line_indices.first().map_or(MdListKind::None, |&idx| {
        strip_markdown_list(lines[idx].text.trim_start()).0
    });
    let next_kind = match first_kind {
        MdListKind::None => MdListKind::Bullet,
        MdListKind::Bullet => MdListKind::Ordered,
        MdListKind::Ordered => MdListKind::Task,
        MdListKind::Task => MdListKind::None,
    };

    let mut ops = Vec::with_capacity(line_indices.len());
    for (ord_idx, &idx) in line_indices.iter().enumerate() {
        let span = lines[idx];
        let indent_len = span
            .text
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        let indent = &span.text[..indent_len];
        let (_, body) = strip_markdown_list(&span.text[indent_len..]);
        let new_line = match next_kind {
            MdListKind::None => format!("{indent}{body}"),
            MdListKind::Bullet => format!("{indent}- {body}"),
            MdListKind::Ordered => format!("{indent}{}. {body}", ord_idx + 1),
            MdListKind::Task => format!("{indent}- [ ] {body}"),
        };
        let end_rel = new_line.len();
        ops.push((
            span.start_byte,
            span.start_byte + span.text.len(),
            new_line,
            end_rel,
            end_rel,
        ));
    }

    build_plan_from_byte_ops(source, ops)
}

// =============================================================================
// 4. Smart Markdown Keys (`Enter`, `Ctrl+Enter`, `Tab`, `Shift+Tab`, `Backspace`, Renumber)
// =============================================================================

/// Smart `Enter` inside a Markdown document:
/// - Continues `- `, `* `, `+ `, `N. ` (incrementing to `N+1. `), `- [ ] ` / `- [x] ` (as `- [ ] `),
///   and `> ` blockquotes.
/// - Clears an empty marker line on second Enter to cleanly exit the list or blockquote.
/// - Returns `None` inside fenced code blocks or on ordinary paragraphs (fall back to native newline).
#[must_use]
pub fn handle_markdown_smart_enter(source: &str, caret: EditPosition) -> Option<EditPlan> {
    let lines = split_lines(source);
    let line_idx = (caret.line as usize).min(lines.len().saturating_sub(1));
    if in_markdown_code_fence(&lines, line_idx) {
        return None;
    }

    let span = lines[line_idx];
    let caret_byte_in_line = utf16_col_to_byte(span.text, caret.col);
    let indent_len = span
        .text
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let indent = &span.text[..indent_len];
    let rest = &span.text[indent_len..];

    // 1. Blockquote continuation (`> `).
    if let Some(after_quote) = rest.strip_prefix("> ") {
        let prefix_end = indent_len + 2;
        if caret_byte_in_line < prefix_end {
            return None;
        }
        if after_quote.trim().is_empty() {
            // Empty quote line: exit blockquote cleanly.
            return Some(build_plan_from_byte_ops(
                source,
                vec![(
                    span.start_byte,
                    span.start_byte + span.text.len(),
                    indent.to_owned(),
                    indent.len(),
                    indent.len(),
                )],
            ));
        }
        let insert_at = span.start_byte + caret_byte_in_line;
        let repl = format!("\n{indent}> ");
        let rel = repl.len();
        return Some(build_plan_from_byte_ops(
            source,
            vec![(insert_at, insert_at, repl, rel, rel)],
        ));
    }

    // 2. List / Task / Ordered list continuation.
    let (marker, body) = parse_list_prefix(rest)?;
    let (full_prefix_len, next_marker, is_empty_item) = if let Some(after_box) = body
        .strip_prefix("[ ] ")
        .or_else(|| body.strip_prefix("[x] "))
        .or_else(|| body.strip_prefix("[X] "))
    {
        (
            indent_len + marker.len() + 4,
            format!("{marker}[ ] "),
            after_box.trim().is_empty(),
        )
    } else if body == "[ ]" || body == "[x]" || body == "[X]" {
        (
            indent_len + marker.len() + body.len(),
            format!("{marker}[ ] "),
            true,
        )
    } else if marker.as_bytes()[0].is_ascii_digit() {
        let num_str = &marker[..marker.len() - 2];
        let delim = marker.as_bytes()[marker.len() - 2] as char;
        let next_num = num_str.parse::<u32>().unwrap_or(1).saturating_add(1);
        (
            indent_len + marker.len(),
            format!("{next_num}{delim} "),
            body.trim().is_empty(),
        )
    } else {
        (
            indent_len + marker.len(),
            marker.to_owned(),
            body.trim().is_empty(),
        )
    };

    if caret_byte_in_line < full_prefix_len {
        return None;
    }

    if is_empty_item {
        // Exit list cleanly by clearing the empty bullet/number/checkbox.
        return Some(build_plan_from_byte_ops(
            source,
            vec![(
                span.start_byte,
                span.start_byte + span.text.len(),
                indent.to_owned(),
                indent.len(),
                indent.len(),
            )],
        ));
    }

    let insert_at = span.start_byte + caret_byte_in_line;
    let repl = format!("\n{indent}{next_marker}");
    let rel = repl.len();
    Some(build_plan_from_byte_ops(
        source,
        vec![(insert_at, insert_at, repl, rel, rel)],
    ))
}

/// Smart `Ctrl+Enter` inside Markdown:
/// - On a task list line (`- [ ]` / `- [x]`), toggles the checkbox in place while keeping the caret.
/// - On a non-task list line, inserts an aligned continuation line below without a new bullet.
/// - Otherwise returns `None` (caller falls back to `EditorCommand::NewlineBelow`).
#[must_use]
pub fn handle_markdown_smart_ctrl_enter(source: &str, caret: EditPosition) -> Option<EditPlan> {
    let lines = split_lines(source);
    let line_idx = (caret.line as usize).min(lines.len().saturating_sub(1));
    if in_markdown_code_fence(&lines, line_idx) {
        return None;
    }
    let span = lines[line_idx];
    let indent_len = span
        .text
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &span.text[indent_len..];
    let (marker, body) = parse_list_prefix(rest)?;

    // If this is a task list line, toggle `[ ]` <-> `[x]` right in place!
    if body.starts_with("[ ]") || body.starts_with("[x]") || body.starts_with("[X]") {
        let new_line = toggle_task_checkbox_line(span.text);
        let caret_byte = utf16_col_to_byte(&new_line, caret.col).min(new_line.len());
        return Some(build_plan_from_byte_ops(
            source,
            vec![(
                span.start_byte,
                span.start_byte + span.text.len(),
                new_line,
                caret_byte,
                caret_byte,
            )],
        ));
    }

    // Otherwise insert an aligned continuation line underneath the list item's text.
    let align_spaces = " ".repeat(indent_len + marker.len());
    let line_end = span.start_byte + span.text.len();
    let repl = format!("\n{align_spaces}");
    let rel = repl.len();
    Some(build_plan_from_byte_ops(
        source,
        vec![(line_end, line_end, repl, rel, rel)],
    ))
}

/// Smart `Tab` / `Shift+Tab` inside Markdown list items: indents or outdents the list prefix
/// while keeping the caret anchored at the same relative position inside the item text.
#[must_use]
pub fn handle_markdown_smart_tab(
    source: &str,
    caret: EditPosition,
    outdent: bool,
    cfg: &ListEditConfig,
) -> Option<EditPlan> {
    let lines = split_lines(source);
    let line_idx = (caret.line as usize).min(lines.len().saturating_sub(1));
    if in_markdown_code_fence(&lines, line_idx) {
        return None;
    }
    let span = lines[line_idx];
    let indent_len = span
        .text
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &span.text[indent_len..];
    parse_list_prefix(rest)?;

    let step = (cfg.tab_size as usize).clamp(1, 8);
    let orig_caret_byte = utf16_col_to_byte(span.text, caret.col);

    let (new_line, new_caret_byte) = if outdent {
        if indent_len == 0 {
            return None;
        }
        let remove = if span.text.as_bytes()[0] == b'\t' {
            1
        } else {
            indent_len.min(step)
        };
        (
            span.text[remove..].to_owned(),
            orig_caret_byte.saturating_sub(remove),
        )
    } else {
        let pad = " ".repeat(step);
        (format!("{pad}{}", span.text), orig_caret_byte + step)
    };

    Some(build_plan_from_byte_ops(
        source,
        vec![(
            span.start_byte,
            span.start_byte + span.text.len(),
            new_line,
            new_caret_byte,
            new_caret_byte,
        )],
    ))
}

/// Smart `Backspace` inside Markdown: if the caret sits right after a list/checkbox/blockquote
/// marker (`- |`, `- [ ] |`, `1. |`, `> |`), removes the marker cleanly in one keystroke.
#[must_use]
pub fn handle_markdown_smart_backspace(source: &str, caret: EditPosition) -> Option<EditPlan> {
    let lines = split_lines(source);
    let line_idx = (caret.line as usize).min(lines.len().saturating_sub(1));
    if in_markdown_code_fence(&lines, line_idx) {
        return None;
    }
    let span = lines[line_idx];
    let caret_byte = utf16_col_to_byte(span.text, caret.col);
    let indent_len = span
        .text
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let rest = &span.text[indent_len..];

    if rest.starts_with("> ") && caret_byte == indent_len + 2 {
        return Some(build_plan_from_byte_ops(
            source,
            vec![(
                span.start_byte + indent_len,
                span.start_byte + indent_len + 2,
                String::new(),
                0,
                0,
            )],
        ));
    }

    let (marker, body) = parse_list_prefix(rest)?;
    let has_box = body.starts_with("[ ] ") || body.starts_with("[x] ") || body.starts_with("[X] ");
    let prefix_len = if has_box {
        marker.len() + 4
    } else {
        marker.len()
    };

    if caret_byte == indent_len + prefix_len {
        return Some(build_plan_from_byte_ops(
            source,
            vec![(
                span.start_byte + indent_len,
                span.start_byte + indent_len + prefix_len,
                String::new(),
                0,
                0,
            )],
        ));
    }

    None
}

/// Renumbers contiguous sibling Markdown ordered list items (`1.`, `2.`, `3.`) around `anchor_line`
/// at the same indentation depth.
#[must_use]
pub fn renumber_markdown_ordered_lists(source: &str, anchor_line: u32) -> Vec<TextEdit> {
    let lines = split_lines(source);
    let idx = (anchor_line as usize).min(lines.len().saturating_sub(1));
    if in_markdown_code_fence(&lines, idx) {
        return Vec::new();
    }

    let parse_ord = |line: &str| -> Option<(usize, usize, char)> {
        let indent = line
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        let rest = &line[indent..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && digits + 1 < rest.len()
            && matches!(rest.as_bytes()[digits], b'.' | b')')
            && rest.as_bytes()[digits + 1] == b' '
        {
            Some((indent, digits, rest.as_bytes()[digits] as char))
        } else {
            None
        }
    };

    let Some((target_indent, _, _)) = parse_ord(lines[idx].text) else {
        return Vec::new();
    };

    let mut start = idx;
    while start > 0 {
        let prev = lines[start - 1].text;
        if let Some((ind, _, _)) = parse_ord(prev)
            && ind == target_indent
        {
            start -= 1;
            continue;
        }
        let prev_indent = prev
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        if !prev.trim().is_empty() && prev_indent > target_indent {
            start -= 1;
            continue;
        }
        break;
    }

    let mut end = idx;
    while end + 1 < lines.len() {
        let next = lines[end + 1].text;
        if let Some((ind, _, _)) = parse_ord(next)
            && ind == target_indent
        {
            end += 1;
            continue;
        }
        let next_indent = next
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        if !next.trim().is_empty() && next_indent > target_indent {
            end += 1;
            continue;
        }
        break;
    }

    let mut edits = Vec::new();
    let mut num = 1u32;
    for (line_i, span) in lines.iter().enumerate().take(end + 1).skip(start) {
        if let Some((ind, digits, _)) = parse_ord(span.text)
            && ind == target_indent
        {
            let current = &span.text[ind..ind + digits];
            let expected = num.to_string();
            if current != expected {
                let start_col = byte_to_utf16_col(span.text, ind);
                let end_col = byte_to_utf16_col(span.text, ind + digits);
                edits.push(TextEdit {
                    range: EditRange::new(
                        EditPosition::new(line_i as u32, start_col),
                        EditPosition::new(line_i as u32, end_col),
                    ),
                    new_text: expected,
                });
            }
            num += 1;
        }
    }

    edits
}

/// Formats a pasted URL over selected text as a Markdown link `[selected](url)`.
#[must_use]
pub fn format_markdown_url_paste_over_selection(
    clipboard_text: &str,
    selected_text: &str,
) -> Option<String> {
    if selected_text.trim().is_empty() {
        return None;
    }
    let url = clipboard_text.trim();
    if !is_http_url(url) {
        return None;
    }
    Some(format!("[{selected_text}]({url})"))
}

// =============================================================================
// Unit Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_all_markdown_inline_formats_and_unwraps_cleanly() {
        let src = "Hello world";
        let sel = [EditRange::new(
            EditPosition::new(0, 6),
            EditPosition::new(0, 11),
        )];

        // Bold wrap & unwrap
        let bold = toggle_markdown_inline(src, &sel, InlineFormatKind::Bold);
        assert_eq!(bold.apply(src), "Hello **world**");
        let unbold =
            toggle_markdown_inline("Hello **world**", &bold.selections, InlineFormatKind::Bold);
        assert_eq!(unbold.apply("Hello **world**"), "Hello world");

        // Italic wrap & unwrap (never steals `**bold**` delimiters)
        let italic = toggle_markdown_inline(src, &sel, InlineFormatKind::Italic);
        assert_eq!(italic.apply(src), "Hello *world*");
        let italic_inside_bold = toggle_markdown_inline(
            "Hello **world**",
            &[EditRange::new(
                EditPosition::new(0, 8),
                EditPosition::new(0, 13),
            )],
            InlineFormatKind::Italic,
        );
        assert_eq!(
            italic_inside_bold.apply("Hello **world**"),
            "Hello ***world***"
        );

        // Highlight, Underline, Strikethrough, InlineCode, InlineMath, Sup, Sub
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::Highlight).apply(src),
            "Hello ==world=="
        );
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::Underline).apply(src),
            "Hello <u>world</u>"
        );
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::Strikethrough).apply(src),
            "Hello ~~world~~"
        );
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::InlineCode).apply(src),
            "Hello `world`"
        );
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::InlineMath).apply(src),
            "Hello $world$"
        );
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::Superscript).apply(src),
            "Hello <sup>world</sup>"
        );
        assert_eq!(
            toggle_markdown_inline(src, &sel, InlineFormatKind::Subscript).apply(src),
            "Hello <sub>world</sub>"
        );
    }

    #[test]
    fn collapsed_caret_expands_to_word_and_inserts_empty_delimiters_on_whitespace() {
        let src = "Hello world";
        let on_word = [EditRange::collapsed(EditPosition::new(0, 8))];
        let plan = toggle_markdown_inline(src, &on_word, InlineFormatKind::Highlight);
        assert_eq!(plan.apply(src), "Hello ==world==");

        let on_blank = [EditRange::collapsed(EditPosition::new(0, 0))];
        let empty = toggle_markdown_inline("", &on_blank, InlineFormatKind::Bold);
        assert_eq!(empty.apply(""), "****");
        assert_eq!(
            empty.selections,
            vec![EditRange::collapsed(EditPosition::new(0, 2))]
        );
    }

    #[test]
    fn headings_lists_blockquotes_checkboxes_links_and_blocks_work_for_markdown_and_typst() {
        // Headings up/down & direct levels 1..=6 (toggle off when equal)
        let s = "Title";
        let r = [EditRange::collapsed(EditPosition::new(0, 2))];
        let h2 = set_heading_level(s, &r, 2, false);
        assert_eq!(h2.apply(s), "## Title");
        assert_eq!(
            set_heading_level("## Title", &r, 2, false).apply("## Title"),
            "Title"
        );
        assert_eq!(set_heading_level(s, &r, 3, true).apply(s), "=== Title");
        assert_eq!(
            adjust_markdown_heading_level("## Title", &r, 1).apply("## Title"),
            "### Title"
        );
        assert_eq!(
            adjust_markdown_heading_level("# Title", &r, -1).apply("# Title"),
            "Title"
        );

        // Task checkboxes
        assert_eq!(
            toggle_task_checkbox("Read docs", &r).apply("Read docs"),
            "- [ ] Read docs"
        );
        assert_eq!(
            toggle_task_checkbox("- [ ] Read docs", &r).apply("- [ ] Read docs"),
            "- [x] Read docs"
        );
        assert_eq!(
            toggle_task_checkbox("- [x] Read docs", &r).apply("- [x] Read docs"),
            "- [ ] Read docs"
        );

        // Cycle list: plain -> bullet -> ordered -> task -> plain
        let l1 = cycle_markdown_list("Item", &r).apply("Item");
        assert_eq!(l1, "- Item");
        let l2 = cycle_markdown_list(&l1, &r).apply(&l1);
        assert_eq!(l2, "1. Item");
        let l3 = cycle_markdown_list(&l2, &r).apply(&l2);
        assert_eq!(l3, "- [ ] Item");
        let l4 = cycle_markdown_list(&l3, &r).apply(&l3);
        assert_eq!(l4, "Item");

        // Blockquotes
        assert_eq!(toggle_blockquote("Note", &r, false).apply("Note"), "> Note");
        assert_eq!(
            toggle_blockquote("> Note", &r, false).apply("> Note"),
            "Note"
        );
        assert_eq!(
            toggle_blockquote("Note", &r, true).apply("Note"),
            "#quote[Note]"
        );
        assert_eq!(
            toggle_blockquote("#quote[Note]", &r, true).apply("#quote[Note]"),
            "Note"
        );

        // Links (Markdown & Typst)
        let sel = [EditRange::new(
            EditPosition::new(0, 0),
            EditPosition::new(0, 5),
        )];
        assert_eq!(
            insert_or_wrap_link("Typst", &sel, false).apply("Typst"),
            "[Typst](https://)"
        );
        assert_eq!(
            insert_or_wrap_link("Typst", &sel, true).apply("Typst"),
            "#link(\"https://\")[Typst]"
        );

        // Display math, code block & horizontal rule
        assert_eq!(
            toggle_display_math(
                "E = mc^2",
                &[EditRange::new(
                    EditPosition::new(0, 0),
                    EditPosition::new(0, 8)
                )],
                false
            )
            .apply("E = mc^2"),
            "$$\nE = mc^2\n$$"
        );
        assert_eq!(
            toggle_code_block(
                "let x = 1;",
                &[EditRange::new(
                    EditPosition::new(0, 0),
                    EditPosition::new(0, 10)
                )]
            )
            .apply("let x = 1;"),
            "```\nlet x = 1;\n```"
        );
        assert_eq!(
            insert_horizontal_rule(
                "Hi",
                &[EditRange::collapsed(EditPosition::new(0, 2))],
                false
            )
            .apply("Hi"),
            "Hi\n---\n"
        );
        assert_eq!(
            insert_horizontal_rule("Hi", &[EditRange::collapsed(EditPosition::new(0, 2))], true)
                .apply("Hi"),
            "Hi\n#line(length: 100%)\n"
        );
    }

    #[test]
    fn smart_enter_ctrl_enter_tab_backspace_and_renumber_work_in_markdown() {
        // Smart Enter continues task list, increments numbered list, and exits empty bullet
        let task = "- [x] Done";
        let enter_task =
            handle_markdown_smart_enter(task, EditPosition::new(0, 10)).expect("task enter");
        assert_eq!(enter_task.apply(task), "- [x] Done\n- [ ] ");

        let num = "1. First";
        let enter_num =
            handle_markdown_smart_enter(num, EditPosition::new(0, 8)).expect("num enter");
        assert_eq!(enter_num.apply(num), "1. First\n2. ");

        let empty_bullet = "- ";
        let exit_bullet =
            handle_markdown_smart_enter(empty_bullet, EditPosition::new(0, 2)).expect("exit");
        assert_eq!(exit_bullet.apply(empty_bullet), "");

        // Smart Ctrl+Enter toggles task checkbox in place
        let ce = handle_markdown_smart_ctrl_enter("- [ ] Buy milk", EditPosition::new(0, 9))
            .expect("toggle");
        assert_eq!(ce.apply("- [ ] Buy milk"), "- [x] Buy milk");

        // Smart Tab / Shift+Tab indents & outdents list items
        let cfg = ListEditConfig::default();
        let tab =
            handle_markdown_smart_tab("- Item", EditPosition::new(0, 6), false, &cfg).expect("tab");
        assert_eq!(tab.apply("- Item"), "  - Item");
        let stab = handle_markdown_smart_tab("  - Item", EditPosition::new(0, 8), true, &cfg)
            .expect("shift+tab");
        assert_eq!(stab.apply("  - Item"), "- Item");

        // Smart Backspace strips marker cleanly
        let bs =
            handle_markdown_smart_backspace("- [ ] Item", EditPosition::new(0, 6)).expect("bs");
        assert_eq!(bs.apply("- [ ] Item"), "Item");

        // Ordered list renumbering
        let doc = "3. Alpha\n7. Beta\n9. Gamma";
        let edits = renumber_markdown_ordered_lists(doc, 1);
        let plan = EditPlan {
            edits,
            selections: Vec::new(),
        };
        assert_eq!(plan.apply(doc), "1. Alpha\n2. Beta\n3. Gamma");

        // URL paste over selection
        assert_eq!(
            format_markdown_url_paste_over_selection("https://example.com", "Example").as_deref(),
            Some("[Example](https://example.com)")
        );
    }
}
