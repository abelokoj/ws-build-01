//! Live Typst 0.15.1 documentation reflection engine for interactive Typst hover popups.
//!
//! Reflects directly against Typst's in-process standard library ([`Func`], [`ParamInfo`],
//! [`CastInfo`], [`Type`], [`Module`], [`Scope`], [`Value`], [`Symbol`], [`Deprecation`]) and
//! converts Typst 0.15.1 docstring markup into clean, navigable GitHub-Flavored Markdown with
//! clickable `typst-doc://` cross-references.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fmt::Write as _;

use typst::Library;
use typst::foundations::{
    AutoValue, CastInfo, Deprecation, Func, Module, NoneValue, ParamInfo, Repr, Scope, Symbol,
    Type, Value,
};
use typst::utils::{Numeric as _, round_with_precision};

use crate::completions::{build_rich_typst_hover_markdown, lookup_typst_doc};
use crate::in_process::shared_library;

/// Maximum number of definitions listed inline when formatting a large [`Module`] (such as `sym`
/// or `emoji`) before summarizing the remainder.
const MAX_MODULE_DEFINITIONS: usize = 80;

/// Threshold above which string-literal union variants (such as `page.paper`'s 98 paper sizes)
/// are collapsed to `str` in compact function signature headers.
const COMPACT_STR_ENUM_COLLAPSE_THRESHOLD: usize = 6;

// =============================================================================
// CastInfo Formatting
// =============================================================================

#[derive(Debug, Clone)]
struct CastItem {
    repr: String,
    is_str_literal: bool,
}

fn collect_cast_items(info: &CastInfo) -> Vec<CastItem> {
    let mut items: Vec<CastItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    info.walk(|entry| {
        let (repr, is_str_literal) = match entry {
            CastInfo::Any => ("any".to_owned(), false),
            CastInfo::Type(ty) => (ty.short_name().to_owned(), false),
            CastInfo::Value(val, _) => {
                let is_str = matches!(val, Value::Str(_));
                (val.repr().to_string(), is_str)
            }
            CastInfo::Union(_) => return,
        };
        if seen.insert(repr.clone()) {
            items.push(CastItem {
                repr,
                is_str_literal,
            });
        }
    });

    items
}

/// Formats a Typst [`CastInfo`] recursively as a deduplicated `" | "` union preserving order.
#[must_use]
pub fn format_cast_info(info: &CastInfo) -> String {
    let items = collect_cast_items(info);
    if items.is_empty() {
        return "never".to_owned();
    }
    items
        .into_iter()
        .map(|it| it.repr)
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Formats a Typst [`CastInfo`] compactly for top-level function signatures.
///
/// When `info` contains more than `max_items` union entries:
/// - If more than 6 string literal variants exist (for example `page.paper`'s 98 paper sizes or
///   `text.weight`'s named weights), those string literals collapse into a single `str` entry.
/// - Any remaining union longer than `max_items` keeps the first `max_items` entries followed by
///   `...`.
#[must_use]
pub fn format_cast_info_compact(info: &CastInfo, max_items: usize) -> String {
    let limit = max_items.max(1);
    let items = collect_cast_items(info);
    if items.is_empty() {
        return "never".to_owned();
    }
    if items.len() <= limit {
        return items
            .into_iter()
            .map(|it| it.repr)
            .collect::<Vec<_>>()
            .join(" | ");
    }

    let str_count = items.iter().filter(|it| it.is_str_literal).count();
    let compacted: Vec<String> = if str_count > COMPACT_STR_ENUM_COLLAPSE_THRESHOLD {
        let mut out = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut inserted_str = false;
        for it in items {
            if it.is_str_literal {
                if !inserted_str && seen.insert("str".to_owned()) {
                    out.push("str".to_owned());
                    inserted_str = true;
                }
            } else if seen.insert(it.repr.clone()) {
                out.push(it.repr);
            }
        }
        out
    } else {
        items.into_iter().map(|it| it.repr).collect()
    };

    if compacted.len() <= limit {
        compacted.join(" | ")
    } else {
        let mut out = compacted.into_iter().take(limit).collect::<Vec<_>>();
        out.push("...".to_owned());
        out.join(" | ")
    }
}

/// Formats a [`CastInfo`] as wrappable inline-code union pills (`\`a\` | \`b\``).
fn format_cast_info_inline_code_union(info: &CastInfo) -> String {
    let items = collect_cast_items(info);
    if items.is_empty() {
        return "`never`".to_owned();
    }
    items
        .into_iter()
        .map(|it| format_inline_code(&sanitize_prose_text(&it.repr)))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn format_inline_code(code: &str) -> String {
    if !code.contains('`') {
        return format!("`{code}`");
    }
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for b in code.bytes() {
        if b == b'`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    let ticks = "`".repeat(max_run + 1);
    if code.starts_with('`') || code.ends_with('`') {
        format!("{ticks} {code} {ticks}")
    } else {
        format!("{ticks}{code}{ticks}")
    }
}

// =============================================================================
// Typst 0.15.1 Docstring -> Standard GFM Markdown Converter
// =============================================================================

/// Converts Typst 0.15.1 docstring markup into standard GitHub-Flavored Markdown with clickable
/// `typst-doc://` links, normalized code fences, GFM tables, and clean prose free of em dashes
/// and centered dots.
#[must_use]
pub fn typst_docs_to_markdown(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed_start = line.trim_start();

        // 1. Fenced code block (```example, ````example, ```preview, ```typ, ```typc, etc.).
        if let Some((indent, fence_len, raw_lang)) = parse_fence_opener(line) {
            let norm_lang = normalize_fence_lang(raw_lang);
            let is_example = is_example_fence_lang(raw_lang);
            let mut body_lines: Vec<&str> = Vec::new();
            idx += 1;
            while idx < lines.len() {
                if is_fence_closer(lines[idx], fence_len) {
                    idx += 1;
                    break;
                }
                body_lines.push(lines[idx]);
                idx += 1;
            }
            let processed = process_code_fence_body(&body_lines, indent, is_example);
            let ticks = "`".repeat(fence_len);
            out_lines.push(format!("{indent}{ticks}{norm_lang}"));
            for bl in processed {
                if bl.is_empty() {
                    out_lines.push(String::new());
                } else {
                    out_lines.push(format!("{indent}{bl}"));
                }
            }
            out_lines.push(format!("{indent}{ticks}"));
            continue;
        }

        // 2. `#example(...)` block.
        if trimmed_start.starts_with("#example(") {
            let (block, next_idx) = collect_balanced_call(&lines, idx, "#example(");
            idx = next_idx;
            if let Some(rendered) = render_example_macro(&block) {
                if !out_lines.last().is_none_or(String::is_empty) {
                    out_lines.push(String::new());
                }
                for rl in rendered.lines() {
                    out_lines.push(rl.to_owned());
                }
                out_lines.push(String::new());
                continue;
            }
        }

        // 3. `#docs-table(...)` block.
        if trimmed_start.starts_with("#docs-table(") {
            let (block, next_idx) = collect_balanced_call(&lines, idx, "#docs-table(");
            idx = next_idx;
            if let Some(rendered) = render_docs_table_macro(&block) {
                if !out_lines.last().is_none_or(String::is_empty) {
                    out_lines.push(String::new());
                }
                for rl in rendered.lines() {
                    out_lines.push(rl.to_owned());
                }
                out_lines.push(String::new());
                continue;
            }
        }

        // 4. Typst headings (`= Title <id>`, `== Sub <id>`, `= #short-or-long[S][L] <id>`).
        if let Some((eq_count, rest_on_line)) = parse_typst_heading_prefix(trimmed_start) {
            let mut combined = rest_on_line.to_owned();
            idx += 1;
            // Handle multiline `#short-or-long[Short][\n  Long title\n] <id>`.
            if combined.trim_start().starts_with("#short-or-long") {
                while !has_two_balanced_brackets(&combined) && idx < lines.len() {
                    combined.push(' ');
                    combined.push_str(lines[idx].trim());
                    idx += 1;
                }
            }
            let heading_md = render_typst_heading(eq_count, &combined);
            out_lines.push(heading_md);
            continue;
        }

        // 5. Regular prose / list line.
        let line_with_list = convert_ordered_list_prefix(line);
        let converted = convert_inline_typst(&line_with_list);
        out_lines.push(converted);
        idx += 1;
    }

    normalize_blank_lines(&out_lines.join("\n"))
}

fn parse_fence_opener(line: &str) -> Option<(&str, usize, &str)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent_len = line.len() - trimmed.len();
    let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
    if ticks < 3 {
        return None;
    }
    let rest = &trimmed[ticks..];
    // Inline code spans on the same line (e.g. ```` ``` `backticks` ``` ````) contain closing
    // backticks on the same line and are NOT fenced blocks.
    if rest.contains('`') {
        return None;
    }
    Some((&line[..indent_len], ticks, rest.trim()))
}

fn is_fence_closer(line: &str, min_ticks: usize) -> bool {
    let trimmed = line.trim();
    let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
    ticks >= min_ticks && trimmed[ticks..].trim().is_empty()
}

fn is_example_fence_lang(raw_lang: &str) -> bool {
    let token = raw_lang
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        token.as_str(),
        "example" | "preview" | "examplec" | "previewc"
    )
}

fn normalize_fence_lang(raw_lang: &str) -> String {
    let token = raw_lang
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match token.as_str() {
        "" | "example" | "preview" | "typ" | "typst" => "typst".to_owned(),
        "examplec" | "previewc" | "typc" => "typc".to_owned(),
        other => other.to_owned(),
    }
}

fn process_code_fence_body(lines: &[&str], fence_indent: &str, is_example: bool) -> Vec<String> {
    let mut raw_lines: Vec<String> = Vec::with_capacity(lines.len());
    for &line in lines {
        let stripped = line.strip_prefix(fence_indent).unwrap_or(line);
        if is_example {
            let trimmed = stripped.trim_start();
            if trimmed.starts_with(">>>") {
                continue;
            }
            if let Some(after) = trimmed.strip_prefix("<<< ") {
                let lead_len = stripped.len() - trimmed.len();
                raw_lines.push(format!("{}{}", &stripped[..lead_len], after));
                continue;
            }
            if trimmed == "<<<" {
                raw_lines.push(String::new());
                continue;
            }
        }
        raw_lines.push(stripped.to_owned());
    }
    trim_empty_edge_lines(&mut raw_lines);
    raw_lines
}

fn dedent_lines(lines: &[&str], strip_example_markers: bool) -> Vec<String> {
    let mut cleaned: Vec<&str> = Vec::with_capacity(lines.len());
    for &line in lines {
        if strip_example_markers && line.trim_start().starts_with(">>>") {
            continue;
        }
        cleaned.push(line);
    }

    let min_indent = cleaned
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.bytes().take_while(|&b| b == b' ' || b == b'\t').count())
        .min()
        .unwrap_or(0);

    let mut out: Vec<String> = Vec::with_capacity(cleaned.len());
    for line in cleaned {
        let unindented = if line.len() >= min_indent {
            &line[min_indent..]
        } else {
            line.trim_start()
        };
        if strip_example_markers {
            if let Some(after) = unindented.strip_prefix("<<< ") {
                out.push(after.to_owned());
                continue;
            }
            if unindented.trim() == "<<<" {
                out.push(String::new());
                continue;
            }
        }
        out.push(unindented.to_owned());
    }
    trim_empty_edge_lines(&mut out);
    out
}

fn trim_empty_edge_lines(lines: &mut Vec<String>) {
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
}

/// Collects a balanced `#macro(...)` call across multiple lines, respecting quoted strings and
/// backtick code fences so parentheses inside strings or code snippets never terminate early.
fn collect_balanced_call(lines: &[&str], start_idx: usize, prefix: &str) -> (String, usize) {
    let mut buf = String::new();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape = false;
    let mut active_fence: Option<usize> = None;
    let mut in_inline_ticks: Option<usize> = None;
    let mut started = false;
    let mut idx = start_idx;

    while idx < lines.len() {
        let line = lines[idx];
        if idx > start_idx {
            buf.push('\n');
        }
        buf.push_str(line);

        if let Some(fence_len) = active_fence {
            if is_fence_closer(line, fence_len) {
                active_fence = None;
            }
            idx += 1;
            continue;
        }
        if started && let Some((_, fence_len, _)) = parse_fence_opener(line) {
            active_fence = Some(fence_len);
            idx += 1;
            continue;
        }

        let scan_start = if idx == start_idx {
            line.find(prefix).unwrap_or(0)
        } else {
            0
        };
        let bytes = line.as_bytes();
        let mut i = scan_start;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(tick_count) = in_inline_ticks {
                if b == b'`' {
                    let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
                    i += run;
                    if run == tick_count {
                        in_inline_ticks = None;
                    }
                    continue;
                }
                i += 1;
                continue;
            }
            if in_string {
                if escape {
                    escape = false;
                } else if b == b'\\' {
                    escape = true;
                } else if b == b'"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            match b {
                b'`' => {
                    let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
                    in_inline_ticks = Some(run);
                    i += run;
                    continue;
                }
                b'"' => in_string = true,
                b'(' => {
                    depth += 1;
                    started = true;
                }
                b')' => {
                    depth = depth.saturating_sub(1);
                    if started && depth == 0 {
                        return (buf, idx + 1);
                    }
                }
                _ => {}
            }
            i += 1;
        }

        idx += 1;
    }

    (buf, idx)
}

fn render_example_macro(block: &str) -> Option<String> {
    let open = block.find("#example(")?;
    let inner = block[open + "#example(".len()..].trim();
    let inner = inner.strip_suffix(')').unwrap_or(inner);

    // Optional `title: "..."` before the fenced code block.
    let title = extract_named_string_arg(inner, "title");

    // Locate the inner fenced code block.
    let inner_lines: Vec<&str> = inner.lines().collect();
    let mut fence_start = None;
    for (i, line) in inner_lines.iter().enumerate() {
        if let Some((_, ticks, lang)) = parse_fence_opener(line) {
            fence_start = Some((i, ticks, lang));
            break;
        }
    }
    let (start_i, fence_len, raw_lang) = fence_start?;
    let mut body_slice: Vec<&str> = Vec::new();
    for line in inner_lines.iter().skip(start_i + 1) {
        if is_fence_closer(line, fence_len) {
            break;
        }
        body_slice.push(line);
    }

    let lang = normalize_fence_lang(raw_lang);
    let dedented = dedent_lines(&body_slice, true);
    let ticks = "`".repeat(fence_len);

    let mut out = String::new();
    if let Some(t) = title {
        let clean_title = sanitize_prose_text(&t);
        if !clean_title.is_empty() {
            let _ = writeln!(out, "**{clean_title}**\n");
        }
    }
    let _ = writeln!(out, "{ticks}{lang}");
    for line in dedented {
        let _ = writeln!(out, "{line}");
    }
    out.push_str(&ticks);
    Some(out)
}

fn extract_named_string_arg(src: &str, key: &str) -> Option<String> {
    let needle = format!("{key}:");
    let pos = src.find(&needle)?;
    let after = src[pos + needle.len()..].trim_start();
    parse_typst_string_literal(after).map(|(s, _)| s)
}

fn parse_typst_string_literal(src: &str) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            match next {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                b'r' => out.push('\r'),
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other as char);
                }
            }
            i += 2;
            continue;
        }
        if b == b'"' {
            return Some((out, i + 1));
        }
        let ch = src[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

fn render_docs_table_macro(block: &str) -> Option<String> {
    let open = block.find("#docs-table(")?;
    let inner = block[open + "#docs-table(".len()..].trim();
    let inner = inner.strip_suffix(')').unwrap_or(inner);

    let mut headers: Vec<String> = Vec::new();
    let mut cells: Vec<String> = Vec::new();
    let mut pos = 0usize;
    let bytes = inner.as_bytes();

    while pos < bytes.len() {
        // Skip whitespace and commas.
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'\n' | b'\r' | b',') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let rest = &inner[pos..];

        // Parse `table.header[C1][C2]...` or `table.header([C1], [C2], ...)`.
        if let Some(after_hdr) = rest.strip_prefix("table.header") {
            pos += "table.header".len();
            let trimmed_after = after_hdr.trim_start();
            pos += after_hdr.len() - trimmed_after.len();
            if inner.as_bytes().get(pos) == Some(&b'(') {
                if let Some((paren_body, consumed)) =
                    parse_balanced_delim(&inner[pos..], b'(', b')')
                {
                    let mut p = 0usize;
                    while p < paren_body.len() {
                        while p < paren_body.len()
                            && matches!(
                                paren_body.as_bytes()[p],
                                b' ' | b'\t' | b'\n' | b'\r' | b','
                            )
                        {
                            p += 1;
                        }
                        if paren_body.as_bytes().get(p) == Some(&b'[')
                            && let Some((cell, c_len)) =
                                parse_balanced_delim(&paren_body[p..], b'[', b']')
                        {
                            headers.push(format_table_cell(&cell));
                            p += c_len;
                        } else {
                            break;
                        }
                    }
                    pos += consumed;
                }
            } else {
                while inner.as_bytes().get(pos) == Some(&b'[') {
                    if let Some((cell, consumed)) = parse_balanced_delim(&inner[pos..], b'[', b']')
                    {
                        headers.push(format_table_cell(&cell));
                        pos += consumed;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }

        // Parse `[cell]` content block.
        if bytes[pos] == b'[' {
            if let Some((cell, consumed)) = parse_balanced_delim(rest, b'[', b']') {
                cells.push(format_table_cell(&cell));
                pos += consumed;
                continue;
            }
            break;
        }

        // Parse `raw(...)` cell (for example `raw(lang: "typ", "\\u{20db}")` in `math.accent`).
        if rest.starts_with("raw(") {
            if let Some((raw_body, consumed)) =
                parse_balanced_delim(&rest["raw".len()..], b'(', b')')
            {
                let extracted = extract_last_string_literal(&raw_body).unwrap_or_default();
                cells.push(format_inline_code(&extracted));
                pos += "raw".len() + consumed;
                continue;
            }
            break;
        }

        // Skip named args like `columns: ...`, `align: ...`, or comments `// ...`.
        if rest.starts_with("//") {
            let nl = rest.find('\n').unwrap_or(rest.len());
            pos += nl;
            continue;
        }
        // Advance to next comma at depth 0.
        pos += skip_to_next_top_level_comma(rest);
    }

    if headers.is_empty() {
        return None;
    }

    let cols = headers.len();
    let mut out = String::new();
    out.push('|');
    for h in &headers {
        let _ = write!(out, " {h} |");
    }
    out.push('\n');
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    for row in cells.chunks(cols) {
        out.push('\n');
        out.push('|');
        for c in 0..cols {
            let text = row.get(c).map(String::as_str).unwrap_or("");
            let _ = write!(out, " {text} |");
        }
    }
    Some(out)
}

fn format_table_cell(raw_cell: &str) -> String {
    let collapsed = raw_cell
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let converted = convert_inline_typst(&collapsed);
    escape_gfm_table_pipes(&converted)
}

fn escape_gfm_table_pipes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ticks: Option<usize> = None;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            for _ in 0..run {
                out.push('`');
            }
            if let Some(open) = in_ticks {
                if run == open {
                    in_ticks = None;
                }
            } else {
                in_ticks = Some(run);
            }
            i += run;
            continue;
        }
        if b == b'|' {
            out.push_str("\\|");
            i += 1;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn extract_last_string_literal(src: &str) -> Option<String> {
    let mut last = None;
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"'
            && let Some((lit, consumed)) = parse_typst_string_literal(&src[i..])
        {
            last = Some(lit);
            i += consumed;
            continue;
        }
        i += 1;
    }
    last
}

fn skip_to_next_top_level_comma(src: &str) -> usize {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut in_str = false;
    let mut escape = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b',' if paren == 0 && bracket == 0 => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// Parses a balanced `open..close` span starting at byte 0 of `src`, respecting inline backticks
/// and string literals. Returns `(inner_slice, total_consumed_bytes)`.
fn parse_balanced_delim(src: &str, open: u8, close: u8) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if bytes.first() != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut in_ticks: Option<usize> = None;
    let mut in_str = false;
    let mut escape = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(tick_count) = in_ticks {
            if b == b'`' {
                let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
                i += run;
                if run == tick_count {
                    in_ticks = None;
                }
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            in_ticks = Some(run);
            i += run;
            continue;
        }
        if open == b'(' && b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some((src[1..i].to_owned(), i + 1));
            }
        }
        i += 1;
    }
    None
}

fn parse_typst_heading_prefix(trimmed: &str) -> Option<(usize, &str)> {
    let eq_count = trimmed.bytes().take_while(|&b| b == b'=').count();
    if eq_count == 0 {
        return None;
    }
    let after = &trimmed[eq_count..];
    if !after.starts_with(' ') {
        return None;
    }
    Some((eq_count, after.trim()))
}

fn has_two_balanced_brackets(s: &str) -> bool {
    let Some(first_open) = s.find('[') else {
        return false;
    };
    let Some((_, first_len)) = parse_balanced_delim(&s[first_open..], b'[', b']') else {
        return false;
    };
    let rest = s[first_open + first_len..].trim_start();
    parse_balanced_delim(rest, b'[', b']').is_some()
}

fn render_typst_heading(eq_count: usize, body: &str) -> String {
    let md_level = (eq_count + 2).min(6);
    let hashes = "#".repeat(md_level);
    let without_label = strip_trailing_typst_label(body.trim());
    let title_raw = if let Some(after) = without_label.strip_prefix("#short-or-long") {
        extract_short_or_long_title(after).unwrap_or_else(|| without_label.to_owned())
    } else {
        without_label.to_owned()
    };
    let title = convert_inline_typst(title_raw.trim());
    format!("{hashes} {}", title.trim())
}

fn strip_trailing_typst_label(s: &str) -> &str {
    let trimmed = s.trim_end();
    if let Some(open) = trimmed.rfind('<')
        && trimmed.ends_with('>')
    {
        let inside = &trimmed[open + 1..trimmed.len() - 1];
        if !inside.is_empty()
            && inside
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
        {
            return trimmed[..open].trim_end();
        }
    }
    trimmed
}

fn extract_short_or_long_title(after_macro: &str) -> Option<String> {
    let first_start = after_macro.find('[')?;
    let (_, first_len) = parse_balanced_delim(&after_macro[first_start..], b'[', b']')?;
    let rest = after_macro[first_start + first_len..].trim_start();
    let (long_inner, _) = parse_balanced_delim(rest, b'[', b']')?;
    let collapsed = long_inner.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(collapsed)
}

fn convert_ordered_list_prefix(line: &str) -> String {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent_len = line.len() - trimmed.len();
    if let Some(rest) = trimmed.strip_prefix("+ ") {
        format!("{}1. {rest}", &line[..indent_len])
    } else {
        line.to_owned()
    }
}

/// Converts inline Typst doc syntax (code spans, `#link`, `@target[supplement]`, `@target`,
/// `#super`/`#sub`, `*bold*`, em-dash/centered-dot prose sanitization) into clean Markdown.
fn convert_inline_typst(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];

        // 1. Inline code span (`...`, ``...``, etc.).
        if b == b'`' {
            let tick_count = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            let content_start = i + tick_count;
            if let Some(close_pos) = find_matching_backticks(bytes, content_start, tick_count) {
                let raw_inner = &input[content_start..close_pos];
                let cleaned_inner = if tick_count == 1 {
                    unwrap_typst_inline_code_wrapper(raw_inner)
                } else {
                    raw_inner
                };
                for _ in 0..tick_count {
                    out.push('`');
                }
                out.push_str(cleaned_inner);
                for _ in 0..tick_count {
                    out.push('`');
                }
                i = close_pos + tick_count;
                continue;
            }
            for _ in 0..tick_count {
                out.push('`');
            }
            i += tick_count;
            continue;
        }

        // 2. External link `#link("https://...")[label]` and `#super[...]` / `#sub[...]`.
        if b == b'#' {
            let rest = &input[i..];
            if let Some((md_link, consumed)) = parse_typst_link_macro(rest) {
                out.push_str(&md_link);
                i += consumed;
                continue;
            }
            if let Some(after) = rest.strip_prefix("#super[")
                && let Some((inner, consumed)) =
                    parse_balanced_delim(&rest["#super".len()..], b'[', b']')
            {
                let _ = after;
                out.push('^');
                out.push_str(&convert_inline_typst(&inner));
                i += "#super".len() + consumed;
                continue;
            }
            if let Some(after) = rest.strip_prefix("#sub[")
                && let Some((inner, consumed)) =
                    parse_balanced_delim(&rest["#sub".len()..], b'[', b']')
            {
                let _ = after;
                out.push('_');
                out.push_str(&convert_inline_typst(&inner));
                i += "#sub".len() + consumed;
                continue;
            }
        }

        // 3. Cross-reference `@target[supplement]` or bare `@target`.
        if b == b'@' {
            let prev_is_word =
                i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if !prev_is_word && let Some((md_ref, consumed)) = parse_typst_cross_ref(&input[i..]) {
                out.push_str(&md_ref);
                i += consumed;
                continue;
            }
        }

        // 4. Typst bold `*word*` -> `**word**` (without corrupting already-bold `**...**`).
        if b == b'*' {
            let prev_is_star = i > 0 && bytes[i - 1] == b'*';
            let next_is_star = bytes.get(i + 1) == Some(&b'*');
            let prev_is_backslash = i > 0 && bytes[i - 1] == b'\\';
            if !prev_is_star
                && !next_is_star
                && !prev_is_backslash
                && bytes
                    .get(i + 1)
                    .is_some_and(|&nb| !nb.is_ascii_whitespace())
                && let Some(close_star) = find_closing_typst_bold(input, i + 1)
            {
                let inner = &input[i + 1..close_star];
                out.push_str("**");
                out.push_str(&convert_inline_typst(inner));
                out.push_str("**");
                i = close_star + 1;
                continue;
            }
        }

        // 5. Sanitize Unicode em dash (U+2014) and centered dot (U+00B7) in prose.
        let ch = input[i..].chars().next().unwrap_or(' ');
        if ch == '\u{2014}' {
            let prev_space = out.ends_with(' ');
            let next_space = input[i + ch.len_utf8()..].starts_with(' ');
            if prev_space && next_space {
                out.push('-');
            } else if prev_space {
                out.push_str("- ");
            } else if next_space {
                out.push_str(" -");
            } else {
                out.push_str(" - ");
            }
            i += ch.len_utf8();
            continue;
        }
        if ch == '\u{00b7}' {
            if out.ends_with(' ') && input[i + ch.len_utf8()..].starts_with(' ') {
                out.pop();
                out.push(',');
            } else {
                out.push(',');
            }
            i += ch.len_utf8();
            continue;
        }

        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn find_matching_backticks(bytes: &[u8], start: usize, count: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            if run == count {
                return Some(i);
            }
            i += run;
            continue;
        }
        i += 1;
    }
    None
}

/// Strips outer `{...}` or `[...]` Typst inline-code mode wrappers when they form a single
/// balanced pair spanning the entire inline code span (e.g. `` `{auto}` `` -> `` `auto` ``,
/// `` `[Hi]` `` -> `` `Hi` ``).
fn unwrap_typst_inline_code_wrapper(inner: &str) -> &str {
    let bytes = inner.as_bytes();
    if bytes.len() < 2 {
        return inner;
    }
    let (open, close) = match (bytes[0], bytes[bytes.len() - 1]) {
        (b'{', b'}') => (b'{', b'}'),
        (b'[', b']') => (b'[', b']'),
        _ => return inner,
    };
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escape = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        if b == b'"' {
            in_str = true;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth = depth.saturating_sub(1);
            if depth == 0 && idx + 1 < bytes.len() {
                // Closed before the end (e.g. `{a} + {b}`); keep untouched!
                return inner;
            }
        }
    }
    if depth == 0 {
        &inner[1..inner.len() - 1]
    } else {
        inner
    }
}

fn parse_typst_link_macro(src: &str) -> Option<(String, usize)> {
    let rest = src.strip_prefix("#link(")?;
    let (url, str_consumed) = parse_typst_string_literal(rest.trim_start())?;
    let ws_before = rest.len() - rest.trim_start().len();
    let after_str = rest[ws_before + str_consumed..].trim_start();
    let after_paren = after_str.strip_prefix(')')?;
    let after_paren_trimmed = after_paren.trim_start();

    let offset_to_bracket = src.len() - after_paren_trimmed.len();
    if after_paren_trimmed.starts_with('[')
        && let Some((label_raw, bracket_consumed)) =
            parse_balanced_delim(after_paren_trimmed, b'[', b']')
    {
        let label = convert_inline_typst(&label_raw);
        let total = offset_to_bracket + bracket_consumed;
        return Some((format!("[{label}]({url})"), total));
    }

    let total = src.len() - after_paren.len();
    Some((format!("[{url}]({url})"), total))
}

fn parse_typst_cross_ref(src: &str) -> Option<(String, usize)> {
    let rest = src.strip_prefix('@')?;
    let bytes = rest.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let mut end = 0usize;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric()
            || matches!(bytes[end], b'-' | b'_' | b'.' | b':' | b'/'))
    {
        end += 1;
    }
    // Strip trailing sentence punctuation (e.g. `See @page.` -> target `page`, keep `.`).
    while end > 0 && matches!(bytes[end - 1], b'.' | b':' | b'/' | b'-') {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let target = &rest[..end];
    let after_target = &rest[end..];
    if after_target.starts_with('[')
        && let Some((supp_raw, consumed)) = parse_balanced_delim(after_target, b'[', b']')
    {
        let supp = convert_inline_typst(&supp_raw);
        return Some((
            format!("[{supp}](typst-doc://{target})"),
            1 + end + consumed,
        ));
    }
    Some((format!("[`{target}`](typst-doc://{target})"), 1 + end))
}

fn find_closing_typst_bold(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut in_ticks: Option<usize> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(tick_count) = in_ticks {
            if b == b'`' {
                let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
                i += run;
                if run == tick_count {
                    in_ticks = None;
                }
                continue;
            }
            i += 1;
            continue;
        }
        if b == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            in_ticks = Some(run);
            i += run;
            continue;
        }
        if b == b'*' {
            let prev_ws = i == start || bytes[i - 1].is_ascii_whitespace();
            let prev_bs = i > 0 && bytes[i - 1] == b'\\';
            let next_star = bytes.get(i + 1) == Some(&b'*');
            if !prev_ws && !prev_bs && !next_star {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn sanitize_prose_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{2014}' => {
                if out.ends_with(' ') {
                    out.push('-');
                } else {
                    out.push_str(" - ");
                }
            }
            '\u{00b7}' => out.push(','),
            other => out.push(other),
        }
    }
    out
}

fn normalize_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0usize;
    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
            blank_run = 0;
        }
    }
    out.trim().to_owned()
}

// =============================================================================
// Function, Parameter, Type, Module, Symbol & Value Hover Formatters
// =============================================================================

fn format_param_qualifiers(param: &ParamInfo) -> String {
    let mut parts: Vec<&'static str> = Vec::new();
    if param.positional() {
        parts.push("positional");
    }
    if param.named() {
        parts.push("named");
    }
    if param.variadic() {
        parts.push("variadic");
    }
    if param.required() {
        parts.push("required");
    }
    parts.join(", ")
}

fn format_func_signature_code(func: &Func, display_name: &str) -> String {
    let mut param_parts: Vec<String> = Vec::new();
    for param in func.params() {
        let prefix = if param.variadic() { ".." } else { "" };
        let name = param
            .name()
            .unwrap_or(if param.variadic() { "args" } else { "_" });
        match &param {
            ParamInfo::Native(native) => {
                let ty_str = format_cast_info_compact(&native.input, 4);
                param_parts.push(format!("{prefix}{name}: {ty_str}"));
            }
            ParamInfo::Closure(_) => {
                if let Some(def) = param.default() {
                    param_parts.push(format!("{prefix}{name}: {}", def.repr()));
                } else {
                    param_parts.push(format!("{prefix}{name}"));
                }
            }
            ParamInfo::Plugin => {
                param_parts.push("..args: bytes".to_owned());
            }
        }
    }

    let ret_suffix = func
        .returns()
        .map(|ret| format_cast_info_compact(ret, 4))
        .filter(|s| !s.is_empty())
        .map(|s| format!(" -> {s}"))
        .unwrap_or_default();

    let single_line = format!("#{display_name}({}){ret_suffix}", param_parts.join(", "));
    if single_line.len() <= 72 || param_parts.len() <= 1 {
        single_line
    } else {
        let mut multi = format!("#{display_name}(\n");
        for part in &param_parts {
            let _ = writeln!(multi, "  {part},");
        }
        let _ = write!(multi, "){ret_suffix}");
        multi
    }
}

fn append_param_section(out: &mut String, param: &ParamInfo, include_enum_values: bool) {
    let name = param
        .name()
        .unwrap_or(if param.variadic() { "args" } else { "_" });
    let qualifiers = format_param_qualifiers(param);
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    if qualifiers.is_empty() {
        let _ = write!(out, "## {name}");
    } else {
        let _ = write!(out, "## {name} ({qualifiers})");
    }

    if let ParamInfo::Native(native) = param {
        let type_union = format_cast_info_inline_code_union(&native.input);
        let _ = write!(out, "\n\n**type:** {type_union}");
    }

    if let Some(def_val) = param.default() {
        let def_repr = sanitize_prose_text(&def_val.repr());
        let _ = write!(out, "\n\n**default:** {}", format_inline_code(&def_repr));
    }

    if let ParamInfo::Native(native) = param {
        let docs_md = typst_docs_to_markdown(native.docs);
        if !docs_md.is_empty() {
            out.push_str("\n\n");
            out.push_str(&docs_md);
        }

        if include_enum_values {
            let documented_values = collect_documented_cast_values(&native.input);
            if !documented_values.is_empty() {
                out.push_str("\n\n### Accepted Values\n");
                for (val_repr, val_doc) in documented_values {
                    let clean_doc = typst_docs_to_markdown(val_doc)
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let _ = write!(
                        out,
                        "\n- {}: {clean_doc}",
                        format_inline_code(&sanitize_prose_text(&val_repr))
                    );
                }
            }
        }
    }
}

fn collect_documented_cast_values(info: &CastInfo) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    info.walk(|entry| {
        if let CastInfo::Value(val, doc) = entry
            && !doc.trim().is_empty()
        {
            let r = val.repr().to_string();
            if seen.insert(r.clone()) {
                out.push((r, *doc));
            }
        }
    });
    out
}

fn find_cast_str_doc(info: &CastInfo, target: &str) -> Option<&'static str> {
    let mut found = None;
    info.walk(|entry| {
        if found.is_none()
            && let CastInfo::Value(Value::Str(s), doc) = entry
            && s.as_str() == target
        {
            found = Some(*doc);
        }
    });
    found
}

fn append_scope_section(out: &mut String, parent_name: &str, scope: &Scope, heading: &str) {
    let items: Vec<_> = scope.iter().collect();
    if items.is_empty() {
        return;
    }

    out.push_str("\n\n");
    out.push_str(heading);
    out.push('\n');

    let shown = items.len().min(MAX_MODULE_DEFINITIONS);
    for (sub_name, binding) in items.iter().take(shown) {
        let qualified = if parent_name.is_empty() {
            sub_name.to_string()
        } else {
            format!("{parent_name}.{sub_name}")
        };
        let summary = brief_value_summary(binding.read());
        let deprecated_tag = if binding.deprecation().is_some() {
            " (deprecated)"
        } else {
            ""
        };
        if let Some(summary) = summary {
            let _ = write!(
                out,
                "\n- [`{qualified}`](typst-doc://{qualified}){deprecated_tag}: {summary}"
            );
        } else {
            let _ = write!(
                out,
                "\n- [`{qualified}`](typst-doc://{qualified}){deprecated_tag}"
            );
        }
    }

    if items.len() > shown {
        let remaining = items.len() - shown;
        let _ = write!(
            out,
            "\n\n*...and {remaining} more definitions in `{parent_name}`.*"
        );
    }
}

fn brief_value_summary(val: &Value) -> Option<String> {
    match val {
        Value::Func(f) => f.docs().and_then(first_sentence_markdown),
        Value::Type(t) => first_sentence_markdown(t.docs()),
        Value::Symbol(s) => {
            let glyph = s.get();
            let safe = safe_symbol_display(glyph);
            let cps = format_codepoints(glyph);
            Some(format!("{} (`{cps}`)", format_inline_code(&safe)))
        }
        Value::Module(m) => {
            let count = m.scope().iter().count();
            Some(format!("module ({count} definitions)"))
        }
        _ => None,
    }
}

fn first_sentence_markdown(raw_docs: &str) -> Option<String> {
    let first_para = raw_docs.split("\n\n").next()?.trim();
    if first_para.is_empty() {
        return None;
    }
    let collapsed = first_para
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let md = convert_inline_typst(&collapsed);
    // Keep up to the first sentence ending with `. ` or `.` (avoiding cutting inside code/links).
    let mut end = md.len();
    let bytes = md.as_bytes();
    let mut in_ticks = false;
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    for (idx, &b) in bytes.iter().enumerate() {
        match b {
            b'`' => in_ticks = !in_ticks,
            b'[' if !in_ticks => bracket_depth += 1,
            b']' if !in_ticks => bracket_depth = bracket_depth.saturating_sub(1),
            b'(' if !in_ticks => paren_depth += 1,
            b')' if !in_ticks => paren_depth = paren_depth.saturating_sub(1),
            b'.' if !in_ticks && bracket_depth == 0 && paren_depth == 0 => {
                let at_end = idx + 1 == bytes.len();
                let next_ws = bytes.get(idx + 1).is_some_and(u8::is_ascii_whitespace);
                if at_end || next_ws {
                    end = idx + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let sentence = md[..end].trim();
    (!sentence.is_empty()).then(|| sentence.to_owned())
}

fn format_deprecation_banner(dep: &Deprecation) -> String {
    let msg = sanitize_prose_text(dep.message());
    match dep.until() {
        Some(ver) => format!("> **Deprecated:** {msg} (planned removal in Typst {ver})"),
        None => format!("> **Deprecated:** {msg}"),
    }
}

/// Formats complete interactive Typst documentation hover Markdown for a Typst [`Func`], including its
/// fenced signature, full converted docstring, every parameter section with full union types and
/// defaults, and clickable `typst-doc://` links to associated scope methods.
#[must_use]
pub fn format_func_hover_markdown(func: &Func) -> String {
    format_func_hover_markdown_named(func, func.name().unwrap_or("anonymous"))
}

fn format_func_hover_markdown_named(func: &Func, display_name: &str) -> String {
    let mut out = String::new();
    let sig = format_func_signature_code(func, display_name);
    let _ = write!(out, "```typst\n{sig}\n```");

    if func.contextual() == Some(true) {
        out.push_str("\n\n*Contextual function: requires a `context` expression.*");
    }

    if let Some(docs) = func.docs() {
        let md = typst_docs_to_markdown(docs);
        if !md.is_empty() {
            out.push_str("\n\n");
            out.push_str(&md);
        }
    }

    for param in func.params() {
        append_param_section(&mut out, &param, false);
    }

    let has_func_scope = func.scope().is_some_and(|s| s.iter().next().is_some());
    if let Some(scope) = func.scope().filter(|_| has_func_scope) {
        append_scope_section(&mut out, display_name, scope, "## Methods & Scope");
    } else if let Some(Value::Type(ty)) = shared_library()
        .global
        .scope()
        .get(display_name)
        .map(|b| b.read())
        && ty.constructor().ok().as_ref() == Some(func)
    {
        append_scope_section(&mut out, display_name, ty.scope(), "## Methods & Scope");
    }

    normalize_blank_lines(&out)
}

/// Formats full hover Markdown for a single parameter of a Typst [`Func`], including parent
/// function link, full type union, default value, converted docs/examples, and documented enum
/// values when available.
#[must_use]
pub fn format_param_hover_markdown(func: &Func, param_name: &str) -> Option<String> {
    format_param_hover_markdown_with_parent(func, func.name().unwrap_or("function"), param_name)
}

fn format_param_hover_markdown_with_parent(
    func: &Func,
    func_path: &str,
    param_name: &str,
) -> Option<String> {
    let param = func.param(param_name)?;
    let mut out = String::new();
    let qualifiers = format_param_qualifiers(&param);
    if qualifiers.is_empty() {
        let _ = write!(out, "## {param_name}");
    } else {
        let _ = write!(out, "## {param_name} ({qualifiers})");
    }

    let _ = write!(
        out,
        "\n\nParameter of [`{func_path}`](typst-doc://{func_path})"
    );

    if let ParamInfo::Native(native) = &param {
        let type_union = format_cast_info_inline_code_union(&native.input);
        let _ = write!(out, "\n\n**type:** {type_union}");
    }

    if let Some(def_val) = param.default() {
        let def_repr = sanitize_prose_text(&def_val.repr());
        let _ = write!(out, "\n\n**default:** {}", format_inline_code(&def_repr));
    }

    if let ParamInfo::Native(native) = &param {
        let docs_md = typst_docs_to_markdown(native.docs);
        if !docs_md.is_empty() {
            out.push_str("\n\n");
            out.push_str(&docs_md);
        }

        let documented_values = collect_documented_cast_values(&native.input);
        if !documented_values.is_empty() {
            out.push_str("\n\n### Accepted Values\n");
            for (val_repr, val_doc) in documented_values {
                let clean_doc = typst_docs_to_markdown(val_doc)
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = write!(
                    out,
                    "\n- {}: {clean_doc}",
                    format_inline_code(&sanitize_prose_text(&val_repr))
                );
            }
        }
    }

    Some(normalize_blank_lines(&out))
}

/// Formats hover Markdown for a specific string enum value accepted by a parameter of `func`
/// (for example `"a4"` on `page.paper` or `"odd"` on `pagebreak.to`).
#[must_use]
pub fn format_param_value_hover_markdown(
    func: &Func,
    param_name: &str,
    str_val: &str,
) -> Option<String> {
    let param = func.param(param_name)?;
    let native = param.to_native()?;
    let val_doc = find_cast_str_doc(&native.input, str_val)?;
    let func_name = func.name().unwrap_or("function");
    let qualified_param = format!("{func_name}.{param_name}");

    let mut out = String::new();
    let _ = write!(
        out,
        "```typst\n{param_name}: {}\n```",
        Value::Str(str_val.into()).repr()
    );
    let _ = write!(
        out,
        "\n\nValue for parameter [`{qualified_param}`](typst-doc://{qualified_param}) of [`{func_name}`](typst-doc://{func_name})"
    );

    let converted = typst_docs_to_markdown(val_doc);
    if !converted.is_empty() {
        out.push_str("\n\n");
        out.push_str(&converted);
    }

    if let Some(summary) = first_sentence_markdown(native.docs) {
        let _ = write!(out, "\n\n**Parameter summary:** {summary}");
    }

    Some(normalize_blank_lines(&out))
}

/// Formats hover Markdown for a built-in Typst [`Type`], including its documentation, optional
/// constructor signature, and clickable `typst-doc://` scope method links.
#[must_use]
pub fn format_type_hover_markdown(ty: Type) -> String {
    let short = ty.short_name();
    let title = ty.title();
    let header_line = if title.eq_ignore_ascii_case(short) {
        format!("type {short}")
    } else {
        format!("type {short} // {title}")
    };

    let mut out = format!("```typst\n{header_line}\n```");

    let docs_md = typst_docs_to_markdown(ty.docs());
    if !docs_md.is_empty() {
        out.push_str("\n\n");
        out.push_str(&docs_md);
    }

    if let Ok(ctor) = ty.constructor() {
        let ctor_sig = format_func_signature_code(&ctor, short);
        let _ = write!(out, "\n\n## Constructor\n\n```typst\n{ctor_sig}\n```");
        if let Some(ctor_docs) = ctor.docs()
            && ctor_docs != ty.docs()
        {
            let ctor_md = typst_docs_to_markdown(ctor_docs);
            if !ctor_md.is_empty() {
                out.push_str("\n\n");
                out.push_str(&ctor_md);
            }
        }
        let _ = write!(
            out,
            "\n\nSee [`{short}.constructor`](typst-doc://{short}.constructor) for full parameter details."
        );
    }

    append_scope_section(&mut out, short, ty.scope(), "## Methods & Scope");
    normalize_blank_lines(&out)
}

/// Formats hover Markdown for a Typst [`Module`], listing its exported definitions with clickable
/// `typst-doc://` links.
#[must_use]
pub fn format_module_hover_markdown(module: &Module) -> String {
    let name = module
        .name()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("module");
    let count = module.scope().iter().count();
    let origin = if module.file_id().is_some() {
        "Imported module"
    } else {
        "Built-in module"
    };

    let mut out = format!(
        "```typst\nmodule {name}\n```\n\n{origin} with {count} definition{}.",
        if count == 1 { "" } else { "s" }
    );
    append_scope_section(&mut out, name, module.scope(), "## Definitions");
    normalize_blank_lines(&out)
}

fn format_codepoints(s: &str) -> String {
    s.chars()
        .map(|c| format!("U+{:04X}", c as u32))
        .collect::<Vec<_>>()
        .join(" ")
}

fn safe_symbol_display(glyph: &str) -> String {
    let mut out = String::with_capacity(glyph.len());
    for ch in glyph.chars() {
        match ch {
            '\u{2014}' => out.push_str("\\u{2014}"),
            '\u{00b7}' => out.push_str("\\u{00b7}"),
            other => out.push(other),
        }
    }
    out
}

/// Formats hover Markdown for a Typst [`Symbol`], displaying its resolved glyph, Unicode
/// codepoints, and available modifier variants.
#[must_use]
pub fn format_symbol_hover_markdown(sym: &Symbol, name: &str) -> String {
    let display_name = if name.trim().is_empty() {
        "symbol"
    } else {
        name.trim()
    };
    let glyph = sym.get();
    let codepoints = format_codepoints(glyph);
    let safe_glyph = safe_symbol_display(glyph);

    let mut out = format!(
        "```typst\n{display_name} // {codepoints}\n```\n\n**Symbol:** {} (`{codepoints}`)",
        format_inline_code(&safe_glyph)
    );

    let variants: Vec<_> = sym.variants().collect();
    if variants.len() > 1 {
        out.push_str("\n\n## Variants\n");
        let base_name = display_name;
        for (mods, val, deprecation) in variants {
            let mod_list: Vec<&str> = mods.into_iter().filter(|m| !m.is_empty()).collect();
            let full_name = if mod_list.is_empty() {
                base_name.to_owned()
            } else {
                format!("{base_name}.{}", mod_list.join("."))
            };
            let v_safe = safe_symbol_display(val);
            let v_cps = format_codepoints(val);
            let dep_note = deprecation
                .map(|msg| format!(" (deprecated: {})", sanitize_prose_text(msg)))
                .unwrap_or_default();
            let _ = write!(
                out,
                "\n- `{full_name}`: {} (`{v_cps}`){dep_note}",
                format_inline_code(&v_safe)
            );
        }
    }

    normalize_blank_lines(&out)
}

/// Formats hover Markdown for any reflected Typst [`Value`], dispatching cleanly to function,
/// type, module, symbol, or literal/constant formatters.
#[must_use]
pub fn format_value_hover_markdown(val: &Value, name: Option<&str>) -> String {
    match val {
        Value::Func(func) => {
            let display = name.or_else(|| func.name()).unwrap_or("anonymous");
            format_func_hover_markdown_named(func, display)
        }
        Value::Type(ty) => format_type_hover_markdown(*ty),
        Value::Module(module) => format_module_hover_markdown(module),
        Value::Symbol(sym) => format_symbol_hover_markdown(sym, name.unwrap_or("symbol")),
        Value::None => format_type_hover_markdown(Type::of::<NoneValue>()),
        Value::Auto => format_type_hover_markdown(Type::of::<AutoValue>()),
        other => {
            let ty = other.ty();
            let ty_short = ty.short_name();
            let val_repr = sanitize_prose_text(&other.repr());
            let code_line = match name {
                Some(n) if !n.is_empty() => format!("#let {n} = {val_repr}"),
                _ => val_repr,
            };
            let mut out = format!(
                "```typst\n{code_line}\n```\n\n**type:** [`{ty_short}`](typst-doc://{ty_short})"
            );

            if let Value::Length(length) = other
                && length.em.is_zero()
            {
                let _ = write!(
                    out,
                    "\n\n**Conversions:** `{}pt = {}mm = {}cm = {}in`",
                    round_with_precision(length.abs.to_pt(), 2),
                    round_with_precision(length.abs.to_mm(), 2),
                    round_with_precision(length.abs.to_cm(), 2),
                    round_with_precision(length.abs.to_inches(), 2),
                );
            } else if let Value::Color(color) = other {
                let hex = color.to_hex();
                let _ = write!(out, "\n\n**Hex:** `{hex}`");
            }

            if let Some(summary) = first_sentence_markdown(ty.docs()) {
                let _ = write!(out, "\n\n{summary}");
            }

            normalize_blank_lines(&out)
        }
    }
}

// =============================================================================
// Interactive `typst-doc://` Target Resolver
// =============================================================================

enum ResolvedTarget {
    Value {
        path: String,
        value: Value,
        deprecation: Option<Deprecation>,
    },
    Param {
        func_path: String,
        func: Func,
        param_name: String,
    },
}

/// Resolves any Typst documentation target path (e.g. `"page"`, `"page.bleed"`, `"page.paper"`,
/// `"table.cell"`, `"math.integral"`, `"array.push"`, `"str"`, `"auto"`, `"none"`, `"sym.alpha"`,
/// `"reference:layout:page"`) against Typst 0.15.1's standard library and returns
/// `Some((title, markdown))`.
#[must_use]
pub fn lookup_typst_doc_target(target: &str) -> Option<(String, String)> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }

    let stripped = trimmed
        .strip_prefix("typst-doc://")
        .unwrap_or(trimmed)
        .trim_start_matches(['#', '@', '$', '/'])
        .trim();
    if stripped.is_empty() {
        return None;
    }

    let lib = shared_library();

    if let Some(resolved) = resolve_target_in_library(lib, stripped) {
        return Some(render_resolved_target(resolved));
    }

    // Fallback to static command catalog for Typst syntax keywords (`#set`, `#show`, `#let`,
    // `#context`, `#for`, `#if`, `#import`, etc.) that are not value bindings in `Library`.
    if let Some(entry) = lookup_typst_doc(stripped) {
        let md = build_rich_typst_hover_markdown(entry, None);
        return Some((entry.name.to_owned(), sanitize_prose_text(&md)));
    }

    None
}

fn render_resolved_target(resolved: ResolvedTarget) -> (String, String) {
    match resolved {
        ResolvedTarget::Value {
            path,
            value,
            deprecation,
        } => {
            let body = format_value_hover_markdown(&value, Some(&path));
            let markdown = match deprecation {
                Some(dep) => format!("{}\n\n{body}", format_deprecation_banner(&dep)),
                None => body,
            };
            (path, markdown)
        }
        ResolvedTarget::Param {
            func_path,
            func,
            param_name,
        } => {
            let title = format!("{func_path}.{param_name}");
            let markdown = format_param_hover_markdown_with_parent(&func, &func_path, &param_name)
                .unwrap_or_else(|| format_func_hover_markdown_named(&func, &func_path));
            (title, markdown)
        }
    }
}

fn resolve_target_in_library(lib: &Library, target: &str) -> Option<ResolvedTarget> {
    // Handle rule-like whitespace targets such as `"set page"` or `"show heading"`.
    if let Some(rest) = target
        .strip_prefix("set ")
        .or_else(|| target.strip_prefix("show "))
    {
        let cleaned = rest.trim();
        if !cleaned.is_empty()
            && let Some(hit) = resolve_target_in_library(lib, cleaned)
        {
            return Some(hit);
        }
    }

    // Direct dotted path (e.g. `page`, `page.bleed`, `table.cell`, `array.push`, `sym.arrow.r`).
    if !target.contains(':') {
        let segs: Vec<&str> = target.split('.').filter(|s| !s.is_empty()).collect();
        return resolve_segments(lib, &segs);
    }

    // Colon-delimited documentation targets (`reference:layout:page`, `json:conversion`,
    // `counter:page-counter`, `reference:foundations:array:push`, `reference:scripting:modules`).
    let without_ref = target
        .strip_prefix("reference:")
        .or_else(|| target.strip_prefix("library:"))
        .unwrap_or(target);

    let colon_parts: Vec<&str> = without_ref.split(':').filter(|s| !s.is_empty()).collect();
    if colon_parts.is_empty() {
        return None;
    }

    // 1. Try treating all colon/dot parts as a nested path (handles `reference:math:equation`,
    //    `reference:math:lr:size`, `reference:pdf:artifact`).
    let all_segs: Vec<&str> = colon_parts
        .iter()
        .flat_map(|p| p.split('.'))
        .filter(|s| !s.is_empty())
        .collect();
    if let Some(hit) = resolve_segments(lib, &all_segs) {
        return Some(hit);
    }

    // 2. If the leading part is a Typst reference category (`layout`, `model`, `foundations`,
    //    `text`, `visualize`, `introspection`, `data-loading`, `loading`, `symbols`, `styling`,
    //    `scripting`, `guides`), try resolving after dropping that category segment.
    if colon_parts.len() >= 2 && is_reference_category(colon_parts[0]) {
        let after_cat: Vec<&str> = colon_parts[1..]
            .iter()
            .flat_map(|p| p.split('.'))
            .filter(|s| !s.is_empty())
            .collect();
        if let Some(hit) = resolve_segments(lib, &after_cat) {
            return Some(hit);
        }
        // Try first item after category (dropping trailing section anchor, e.g.
        // `reference:layout:page:styling` -> `page`).
        let first_item: Vec<&str> = colon_parts[1]
            .split('.')
            .filter(|s| !s.is_empty())
            .collect();
        if let Some(hit) = resolve_segments(lib, &first_item) {
            return Some(hit);
        }
        // Handle plural concept names like `reference:scripting:modules` -> `module`.
        if let Some(singular) = colon_parts[1].strip_suffix('s')
            && let Some(hit) = resolve_segments(lib, &[singular])
        {
            return Some(hit);
        }
    }

    // 3. Otherwise treat `item:section-anchor` (like `json:conversion`, `counter:page-counter`,
    //    `repr:debugging-only`, `std:conditional-access`) by resolving the prefix before `:`.
    let head_segs: Vec<&str> = colon_parts[0]
        .split('.')
        .filter(|s| !s.is_empty())
        .collect();
    resolve_segments(lib, &head_segs)
}

fn is_reference_category(seg: &str) -> bool {
    matches!(
        seg,
        "foundations"
            | "introspection"
            | "layout"
            | "data-loading"
            | "loading"
            | "math"
            | "model"
            | "symbols"
            | "text"
            | "visualize"
            | "pdf"
            | "html"
            | "svg"
            | "png"
            | "bundle"
            | "styling"
            | "scripting"
            | "guides"
    )
}

fn resolve_segments(lib: &Library, segments: &[&str]) -> Option<ResolvedTarget> {
    let (&first, rest) = segments.split_first()?;

    let (mut current_val, mut deprecation) = match first {
        "none" => (Value::Type(Type::of::<NoneValue>()), None),
        "auto" => (Value::Type(Type::of::<AutoValue>()), None),
        "std" => (Value::Module(lib.global.clone().with_name("std")), None),
        "global" => (Value::Module(lib.global.clone()), None),
        other => {
            let binding = lib
                .global
                .scope()
                .get(other)
                .or_else(|| lib.math.scope().get(other))?;
            (binding.read().clone(), binding.deprecation().copied())
        }
    };

    let mut path_parts: Vec<&str> = vec![first];

    for (idx, &seg) in rest.iter().enumerate() {
        let is_last = idx + 1 == rest.len();

        // 1. Sub-definition inside module / type / function scope (e.g. `table.cell`,
        //    `array.push`, `figure.caption`, `math.integral`, `sym.alpha`).
        if let Some((next_val, next_dep)) = current_val
            .scope()
            .and_then(|s| s.get(seg))
            .map(|b| (b.read().clone(), b.deprecation().copied()))
        {
            current_val = next_val;
            deprecation = next_dep;
            path_parts.push(seg);
            continue;
        }

        // 2. Type constructor (`dictionary.constructor`, `str.constructor`, etc.).
        if seg == "constructor"
            && let Value::Type(ty) = current_val
            && let Ok(ctor) = ty.constructor()
        {
            current_val = Value::Func(ctor);
            deprecation = None;
            path_parts.push(seg);
            continue;
        }

        // 3. Function parameter (`page.bleed`, `page.paper`, `math.lr.size`, `figure.placement`).
        if is_last
            && let Value::Func(ref func) = current_val
            && func.param(seg).is_some()
        {
            return Some(ResolvedTarget::Param {
                func_path: path_parts.join("."),
                func: func.clone(),
                param_name: seg.to_owned(),
            });
        }

        // 4. Symbol modifier chaining (`sym.arrow.r`, `sym.gt.eq.not`, `emoji.face.halo`).
        if let Value::Symbol(ref sym) = current_val
            && let Ok(modified) = sym.clone().modified((), seg)
        {
            current_val = Value::Symbol(modified);
            deprecation = None;
            path_parts.push(seg);
            continue;
        }

        return None;
    }

    Some(ResolvedTarget::Value {
        path: path_parts.join("."),
        value: current_val,
        deprecation,
    })
}

// =============================================================================
// Unit Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup_global_func(name: &str) -> Func {
        let lib = shared_library();
        lib.global
            .scope()
            .get(name)
            .expect("global binding exists")
            .read()
            .clone()
            .cast::<Func>()
            .expect("binding is Func")
    }

    #[test]
    fn format_cast_info_flattens_dedups_and_compacts_paper_enum() {
        let page = lookup_global_func("page");
        let paper = page.param("paper").expect("page.paper exists");
        let native = paper.to_native().expect("native param");

        let full = format_cast_info(&native.input);
        assert!(full.contains("\"a4\""), "full union missing a4: {full}");
        assert!(
            full.contains("\"us-letter\""),
            "full union missing us-letter"
        );
        assert!(
            full.matches(" | ").count() >= 90,
            "expected all 98 paper sizes in full union, got {}",
            full.matches(" | ").count()
        );

        let compact = format_cast_info_compact(&native.input, 4);
        assert_eq!(compact, "str");

        let union = CastInfo::Union(vec![
            CastInfo::Any,
            CastInfo::Type(Type::of::<i64>()),
            CastInfo::Union(vec![
                CastInfo::Type(Type::of::<i64>()),
                CastInfo::Value(Value::Bool(true), ""),
                CastInfo::Type(Type::of::<f64>()),
                CastInfo::Type(Type::of::<typst::foundations::Str>()),
                CastInfo::Type(Type::of::<typst::foundations::Bytes>()),
            ]),
        ]);
        assert_eq!(
            format_cast_info(&union),
            "any | int | true | float | str | bytes"
        );
        assert_eq!(
            format_cast_info_compact(&union, 4),
            "any | int | true | float | ..."
        );
    }

    #[test]
    fn typst_docs_to_markdown_converts_headings_fences_examples_tables_refs_and_inline() {
        let raw = r#"Layouts content with `{auto}` and `[Hi]`.

= Example <example>
```example
>>> #set page(margin: auto)
<<< #import "utils.typ"
#set page("us-letter")
```

= #short-or-long[Short][Long heading title] <long-id>
== Subsection <sub-id>

See @page.bleed[`bleed`], @guides:page-setup[Guide for Page Setup], and bare @array.push.
Also visit #link("https://typst.app")[Typst Docs] with *bold* text <EM_DASH> no em dash!
Contact test@example.com for details.

+ First item
+ Second item

#example(
  title: "Custom figure",
  ```
  >>> #set par(spacing: 0.3em)
  #figure(rect[Hi])
  ```
)

#docs-table(
  table.header[JSON value][Converted into Typst],

  [`null`],
  [`{none}`],

  [number],
  [@float or @int],
)
"#;

        let raw = raw.replace("<EM_DASH>", "\u{2014}");
        let md = typst_docs_to_markdown(&raw);
        assert!(md.contains("`auto`"), "unwrapped auto: {md}");
        assert!(md.contains("`Hi`"), "unwrapped Hi: {md}");
        assert!(md.contains("### Example"), "heading level 3: {md}");
        assert!(!md.contains("<example>"), "label stripped: {md}");
        assert!(md.contains("### Long heading title"), "short-or-long: {md}");
        assert!(md.contains("#### Subsection"), "heading level 4: {md}");
        assert!(
            md.contains("```typst\n#import \"utils.typ\"\n#set page(\"us-letter\")\n```"),
            "example fence normalized: {md}"
        );
        assert!(!md.contains(">>>"), "hidden setup line dropped: {md}");
        assert!(!md.contains("<<<"), "display prefix stripped: {md}");
        assert!(
            md.contains("[`bleed`](typst-doc://page.bleed)"),
            "cross ref with supplement: {md}"
        );
        assert!(
            md.contains("[Guide for Page Setup](typst-doc://guides:page-setup)"),
            "guide ref: {md}"
        );
        assert!(
            md.contains("[`array.push`](typst-doc://array.push)."),
            "bare cross ref preserves trailing period: {md}"
        );
        assert!(
            md.contains("[Typst Docs](https://typst.app)"),
            "external link: {md}"
        );
        assert!(md.contains("**bold**"), "typst bold converted: {md}");
        assert!(md.contains("test@example.com"), "email untouched: {md}");
        assert!(
            md.contains("1. First item\n1. Second item"),
            "ordered list: {md}"
        );
        assert!(
            md.contains("**Custom figure**\n\n```typst\n#figure(rect[Hi])\n```"),
            "example macro: {md}"
        );
        assert!(md.contains("| JSON value | Converted into Typst |\n| --- | --- |\n| `null` | `none` |\n| number | [`float`](typst-doc://float) or [`int`](typst-doc://int) |"), "docs-table GFM: {md}");
        assert!(!md.contains('\u{2014}'), "zero em dashes: {md}");
        assert!(!md.contains('\u{00b7}'), "zero centered dots: {md}");
        assert!(!md.contains("\n\n\n"), "no triple blank lines: {md}");
    }

    #[test]
    fn format_func_param_and_value_hovers_match_tinymist_depth() {
        let page = lookup_global_func("page");
        let page_md = format_func_hover_markdown(&page);
        assert!(page_md.starts_with("```typst\n#page("));
        assert!(page_md.contains("paper: str"));
        assert!(page_md.contains("## paper (named)"));
        assert!(page_md.contains("## width (named)"));
        assert!(page_md.contains("## supplement (named)"));
        assert!(page_md.contains("**type:** `\"a0\"` | `\"a1\"`"));
        assert!(page_md.contains("**default:** `\"a4\"`"));
        assert!(page_md.contains("typst-doc://page.bleed"));
        assert!(!page_md.contains('\u{2014}'));
        assert!(!page_md.contains('\u{00b7}'));

        let paper_md = format_param_hover_markdown(&page, "paper").expect("paper param md");
        assert!(paper_md.contains("## paper (named)"));
        assert!(paper_md.contains("Parameter of [`page`](typst-doc://page)"));
        assert!(paper_md.contains("### Accepted Values"));
        assert!(paper_md.contains("210.0"));

        let a4_md = format_param_value_hover_markdown(&page, "paper", "a4").expect("a4 value md");
        assert!(a4_md.contains("paper: \"a4\""));
        assert!(a4_md.contains("[`page.paper`](typst-doc://page.paper)"));
        assert!(a4_md.contains("210.0"));

        let counter = lookup_global_func("counter");
        let counter_md = format_func_hover_markdown(&counter);
        assert!(counter_md.contains("## Methods & Scope"));
        assert!(counter_md.contains("[`counter.step`](typst-doc://counter.step)"));
        assert!(counter_md.contains("[`counter.display`](typst-doc://counter.display)"));

        let table = lookup_global_func("table");
        let table_md = format_func_hover_markdown(&table);
        assert!(table_md.contains("## Methods & Scope"));
        assert!(table_md.contains("[`table.cell`](typst-doc://table.cell)"));
        assert!(table_md.contains("[`table.header`](typst-doc://table.header)"));

        let gradient_val = shared_library()
            .global
            .scope()
            .get("gradient")
            .expect("gradient exists")
            .read();
        let Value::Type(gradient_ty) = gradient_val else {
            panic!("expected gradient to be a Type");
        };
        let gradient_md = format_type_hover_markdown(*gradient_ty);
        assert!(gradient_md.contains("## Methods & Scope"));
        assert!(gradient_md.contains("[`gradient.linear`](typst-doc://gradient.linear)"));

        // Verify symbol hover escapes em-dash and centered-dot glyphs cleanly.
        for sym_target in ["sym.dash.em", "sym.dot.c"] {
            let (title, md) = lookup_typst_doc_target(sym_target).expect("symbol target resolves");
            assert_eq!(title, sym_target);
            assert!(!md.contains('\u{2014}'));
            assert!(!md.contains('\u{00b7}'));
        }
    }

    #[test]
    fn lookup_typst_doc_target_resolves_all_stdlib_shapes() {
        let cases = [
            ("page", "page"),
            ("#page", "page"),
            ("@page.bleed", "page.bleed"),
            ("page.paper", "page.paper"),
            ("text", "text"),
            ("table.cell", "table.cell"),
            ("math.integral", "math.integral"),
            ("array.push", "array.push"),
            ("str", "str"),
            ("length", "length"),
            ("auto", "auto"),
            ("none", "none"),
            ("sym.alpha", "sym.alpha"),
            ("sym.arrow.r", "sym.arrow.r"),
            ("reference:layout:page", "page"),
            ("reference:foundations:array:push", "array.push"),
            ("json:conversion", "json"),
            ("dictionary.constructor", "dictionary.constructor"),
        ];

        for (query, expected_title) in cases {
            let (title, md) = lookup_typst_doc_target(query)
                .unwrap_or_else(|| panic!("expected target `{query}` to resolve"));
            assert_eq!(title, expected_title, "wrong title for `{query}`");
            assert!(!md.is_empty(), "empty markdown for `{query}`");
            assert!(!md.contains('\u{2014}'), "em dash found in `{query}`");
            assert!(!md.contains('\u{00b7}'), "centered dot found in `{query}`");
        }

        assert!(lookup_typst_doc_target("nonexistent_symbol_xyz").is_none());
    }

    #[test]
    fn all_global_stdlib_bindings_format_without_panics_or_forbidden_punctuation() {
        let lib = shared_library();
        for (name, binding) in lib.global.scope().iter() {
            let md = format_value_hover_markdown(binding.read(), Some(name.as_str()));
            assert!(!md.is_empty(), "empty hover markdown for `{name}`");
            assert!(
                !md.contains('\u{2014}'),
                "em dash leaked into `{name}`:\n{md}"
            );
            assert!(
                !md.contains('\u{00b7}'),
                "centered dot leaked into `{name}`:\n{md}"
            );
        }
    }
}
