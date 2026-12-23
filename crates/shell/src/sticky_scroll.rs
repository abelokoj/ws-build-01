//! Sticky Scroll for Code, Markdown, and Typst documents.
//!
//! Computes the active stack of enclosing scopes (headings, modules, types, `impl` blocks,
//! functions, and Typst `#let`/`#show` blocks) strictly above the top visible editor line,
//! and renders a compact clickable NSH bar that consumes zero vertical space when disabled
//! or when no enclosing scopes are active.

#![forbid(unsafe_code)]

use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

/// Maximum character width of a sticky scope header label before ellipsizing.
const MAX_LABEL_CHARS: usize = 88;

/// Structural category of a pinned sticky-scroll scope header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StickyScopeKind {
    /// Markdown (`#`..`######`) or Typst (`=`..`======`) heading.
    Heading,
    /// Function or method definition (`fn`, `def`, `function`, `func`, Typst `#let f(...)`).
    Function,
    /// Type declaration (`struct`, `enum`, `trait`, `class`, `interface`, etc.).
    TypeDef,
    /// Rust `impl` block.
    ImplBlock,
    /// Module or namespace declaration (`mod`, `namespace`).
    Module,
    /// Generic structural block (such as Typst `#show` or block `#let` bindings).
    Block,
}

/// Single enclosing scope header pinned above the editor viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickyScopeLine {
    /// 0-based source line number of the scope header.
    pub line_0: u32,
    /// Compact display label (trimmed source header, truncated cleanly to 88 characters).
    pub label: String,
    /// 0-based nesting depth within the document's active scope hierarchy.
    pub depth: u8,
    /// Structural kind used for visual accent styling.
    pub kind: StickyScopeKind,
}

/// Precomputed active interval for a single structural scope header in [`StickyScopeIndex`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexedScopeSpan {
    /// First `top_visible_line` (inclusive) at which this scope is active on the sticky stack.
    active_start: u32,
    /// First `top_visible_line` (exclusive) after this scope has been popped (`u32::MAX` if open to EOF).
    active_end: u32,
    /// 0-based source line number of the scope header.
    line_0: u32,
    /// Truncated display label for the sticky header row.
    label: String,
    /// Stack nesting depth at push time (invariant while the frame lives on the LIFO stack).
    depth: u8,
    /// Structural kind used for visual accent styling.
    kind: StickyScopeKind,
}

/// Pre-indexed sticky-scroll scope table built once per `(source, lang)` document edit so
/// 120 Hz scroll updates resolve active headers in microseconds instead of rescanning lines
/// `0..top_visible_line` on every scrolled line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StickyScopeIndex {
    spans: Vec<IndexedScopeSpan>,
}

impl StickyScopeIndex {
    /// Builds a complete single-pass sticky-scroll interval index for `source` in `lang`.
    #[must_use]
    pub fn build(source: &str, lang: &str) -> Self {
        if source.is_empty() {
            return Self::default();
        }
        let normalized = lang.trim().to_ascii_lowercase();
        let spans = match normalized.as_str() {
            "markdown" | "md" | "mdx" | "gfm" => index_markdown_scopes(source),
            "typst" | "typ" => index_typst_scopes(source),
            "python" | "py" | "pyi" | "pyw" => index_python_scopes(source),
            _ => index_brace_scopes(source, &normalized),
        };
        Self { spans }
    }

    /// Queries the active sticky-scroll scope headers strictly above `top_visible_line`, capped
    /// to the deepest `max_lines` scopes in outer-to-inner order.
    #[must_use]
    pub fn scopes_at(&self, top_visible_line: u32, max_lines: usize) -> Vec<StickyScopeLine> {
        if top_visible_line == 0 || max_lines == 0 || self.spans.is_empty() {
            return Vec::new();
        }
        // `self.spans` is sorted in non-decreasing `active_start` (push) order.
        let upper = self
            .spans
            .partition_point(|span| span.active_start <= top_visible_line);
        let mut scopes = Vec::new();
        for span in &self.spans[..upper] {
            if top_visible_line < span.active_end {
                scopes.push(StickyScopeLine {
                    line_0: span.line_0,
                    label: span.label.clone(),
                    depth: span.depth,
                    kind: span.kind,
                });
            }
        }
        if scopes.len() > max_lines {
            let drop_count = scopes.len() - max_lines;
            scopes.drain(..drop_count);
        }
        scopes
    }
}

/// Computes the enclosing sticky-scroll scope headers strictly above `top_visible_line`.
///
/// Returns an empty `Vec` when `top_visible_line == 0` or `max_lines == 0`.
/// When more than `max_lines` enclosing scopes are active, returns the deepest
/// `max_lines` scopes in outer-to-inner order so the innermost context stays visible.
#[must_use]
pub fn compute_sticky_scopes(
    source: &str,
    lang: &str,
    top_visible_line: u32,
    max_lines: usize,
) -> Vec<StickyScopeLine> {
    if top_visible_line == 0 || max_lines == 0 || source.is_empty() {
        return Vec::new();
    }

    let normalized = lang.trim().to_ascii_lowercase();
    let mut scopes = match normalized.as_str() {
        "markdown" | "md" | "mdx" | "gfm" => compute_markdown_scopes(source, top_visible_line),
        "typst" | "typ" => compute_typst_scopes(source, top_visible_line),
        "python" | "py" | "pyi" | "pyw" => compute_python_scopes(source, top_visible_line),
        _ => compute_brace_scopes(source, top_visible_line, &normalized),
    };

    if scopes.len() > max_lines {
        let drop_count = scopes.len() - max_lines;
        scopes.drain(..drop_count);
    }
    scopes
}

/// Renders the compact sticky-scroll header bar pinned above the code editor.
///
/// Overlays the top of the editor surface with absolute positioning (leaving the right scrollbar
/// track unobstructed) so scope transitions never reflow or shift the editor viewport height.
/// Clicking any row invokes `on_jump_line(scope.line_0)`.
pub(crate) fn sticky_scroll_bar_view(
    scopes: Memo<Vec<StickyScopeLine>>,
    enabled: Signal<bool>,
    on_jump_line: impl Fn(u32) + Copy + 'static,
) -> impl IntoElement {
    when(
        move || enabled.get() && !scopes.with(Vec::is_empty),
        move || {
            view()
                .test_id("editor-sticky-scroll-bar")
                .absolute()
                .top_0()
                .left_0()
                .right(px(ecclesia_ui::theme::SCROLLBAR_TRACK_WIDTH_PX))
                .flex_col()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .shadow_sm()
                .child(each(
                    move || scopes.get(),
                    |scope: &StickyScopeLine| {
                        format!(
                            "{}:{}:{:?}:{}",
                            scope.line_0, scope.depth, scope.kind, scope.label
                        )
                    },
                    move |row_sig, idx| {
                        let scope = row_sig.get_untracked();
                        let target_line = scope.line_0;
                        let line_1based = target_line.saturating_add(1);
                        let kind = scope.kind;
                        let indent_px = 8.0 + f32::from(scope.depth.min(6)) * 12.0;
                        let line_label = format!("L{line_1based}");
                        let a11y_label = SharedString::from(format!(
                            "Jump to line {line_1based}: {}",
                            scope.label
                        ));

                        button()
                            .accessibility_label(a11y_label)
                            .cursor(Cursor::Pointer)
                            .on_press(move || on_jump_line(target_line))
                            .w_full()
                            .min_h(px(22.0))
                            .py(px(1.5))
                            .pl(px(indent_px))
                            .pr(px(10.0))
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .style_when(
                                move || idx.get() > 0,
                                |s| {
                                    s.border_t_1()
                                        .border_color(move || theme().border.opacity(0.45))
                                },
                            )
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded(px(3.0))
                                    .flex_shrink(0.0)
                                    .bg(move || kind_accent_color(kind)),
                            )
                            .child(
                                view().min_w(px(40.0)).flex_shrink(0.0).child(
                                    text(line_label)
                                        .whitespace_nowrap()
                                        .tabular_nums()
                                        .text_size(px(10.5))
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .text_color(move || theme().muted_foreground),
                                ),
                            )
                            .child(
                                view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                    text(scope.label)
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1u32)
                                        .text_overflow(nsh_core::EllipsizeMode::Tail)
                                        .text_color(move || theme().foreground),
                                ),
                            )
                    },
                ))
        },
    )
}

/// Resolves a semantic accent color for each [`StickyScopeKind`] from `nsh_base::theme()`.
fn kind_accent_color(kind: StickyScopeKind) -> AdaptiveColor {
    let t = theme();
    match kind {
        StickyScopeKind::Heading => t.primary,
        StickyScopeKind::Function => t.color("info").unwrap_or(t.primary),
        StickyScopeKind::TypeDef => t.color("warning").unwrap_or(t.primary),
        StickyScopeKind::ImplBlock => t.color("success").unwrap_or(t.secondary_foreground),
        StickyScopeKind::Module => t.muted_foreground,
        StickyScopeKind::Block => t.secondary_foreground,
    }
}

/// Trims a scope header line and truncates cleanly at [`MAX_LABEL_CHARS`] Unicode scalars.
fn truncate_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut chars = trimmed.chars();
    let mut out = String::new();
    for _ in 0..MAX_LABEL_CHARS {
        let Some(ch) = chars.next() else {
            return out;
        };
        out.push(ch);
    }
    if chars.next().is_some() {
        out.pop();
        out.push('…');
    }
    out
}

/// Single-pass Markdown scope indexer matching [`compute_markdown_scopes`] exactly across every line.
fn index_markdown_scopes(source: &str) -> Vec<IndexedScopeSpan> {
    let mut spans: Vec<IndexedScopeSpan> = Vec::new();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut open_fence: Option<(char, usize)> = None;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let leading_spaces = count_leading_spaces(line);

        if let Some((fence_ch, fence_len)) = open_fence {
            if leading_spaces <= 3 && is_closing_fence(line.trim_start(), fence_ch, fence_len) {
                open_fence = None;
            }
            continue;
        }

        if leading_spaces <= 3
            && let Some(fence) = parse_opening_fence(line.trim_start())
        {
            open_fence = Some(fence);
            continue;
        }

        if leading_spaces <= 3
            && let Some((level, heading_text)) = parse_markdown_atx_heading(line.trim_start())
        {
            let pop_end = line_0.saturating_add(1);
            while stack.last().is_some_and(|&(top_lvl, _)| top_lvl >= level) {
                if let Some((_, span_idx)) = stack.pop() {
                    spans[span_idx].active_end = pop_end;
                }
            }
            let hashes = "#".repeat(usize::from(level));
            let formatted = if heading_text.is_empty() {
                hashes
            } else {
                format!("{hashes} {heading_text}")
            };
            let depth = u8::try_from(stack.len()).unwrap_or(u8::MAX);
            let span_idx = spans.len();
            spans.push(IndexedScopeSpan {
                active_start: line_0.saturating_add(1),
                active_end: u32::MAX,
                line_0,
                label: truncate_label(&formatted),
                depth,
                kind: StickyScopeKind::Heading,
            });
            stack.push((level, span_idx));
        }
    }

    spans
}

/// Single-pass Typst scope indexer matching [`compute_typst_scopes`] exactly across every line.
fn index_typst_scopes(source: &str) -> Vec<IndexedScopeSpan> {
    enum StackTag {
        Heading { level: u8, span_idx: usize },
        Block { open_depth: usize, span_idx: usize },
    }
    struct PendingTypstBlock {
        line_0: u32,
        label: String,
        kind: StickyScopeKind,
        expected_depth: usize,
    }

    let mut spans: Vec<IndexedScopeSpan> = Vec::new();
    let mut stack: Vec<StackTag> = Vec::new();
    let mut pending: Option<PendingTypstBlock> = None;
    let mut brace_depth: usize = 0;
    let mut in_block_comment = false;
    let mut open_raw_ticks: Option<usize> = None;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        if let Some(ticks) = open_raw_ticks {
            if contains_closing_backticks(trimmed, ticks) {
                open_raw_ticks = None;
            }
            continue;
        }
        if !in_block_comment && let Some(ticks) = starts_typst_raw_fence(trimmed) {
            if !has_inline_closing_backticks(trimmed, ticks) {
                open_raw_ticks = Some(ticks);
            }
            continue;
        }

        if !in_block_comment
            && brace_depth == 0
            && let Some((level, heading_text)) = parse_typst_heading(trimmed)
        {
            pending = None;
            let pop_end = line_0.saturating_add(1);
            while let Some(top) = stack.last() {
                let should_pop = match *top {
                    StackTag::Heading { level: top_lvl, .. } => top_lvl >= level,
                    StackTag::Block { .. } => true,
                };
                if !should_pop {
                    break;
                }
                if let Some(StackTag::Heading { span_idx, .. } | StackTag::Block { span_idx, .. }) =
                    stack.pop()
                {
                    spans[span_idx].active_end = pop_end;
                }
            }
            let eqs = "=".repeat(usize::from(level));
            let formatted = if heading_text.is_empty() {
                eqs
            } else {
                format!("{eqs} {heading_text}")
            };
            let depth = u8::try_from(stack.len()).unwrap_or(u8::MAX);
            let span_idx = spans.len();
            spans.push(IndexedScopeSpan {
                active_start: line_0.saturating_add(1),
                active_end: u32::MAX,
                line_0,
                label: truncate_label(&formatted),
                depth,
                kind: StickyScopeKind::Heading,
            });
            stack.push(StackTag::Heading { level, span_idx });
            continue;
        }

        if !in_block_comment && let Some(kind) = classify_typst_block_header(trimmed) {
            pending = Some(PendingTypstBlock {
                line_0,
                label: truncate_label(trimmed),
                kind,
                expected_depth: brace_depth,
            });
        }

        let events = scan_brace_events(line, &mut in_block_comment, false);
        let next_line = line_0.saturating_add(1);
        for event in events {
            match event {
                BraceEvent::Open => {
                    let depth_before = brace_depth;
                    brace_depth = brace_depth.saturating_add(1);
                    if let Some(p) = pending.take() {
                        if p.expected_depth == depth_before {
                            let depth = u8::try_from(stack.len()).unwrap_or(u8::MAX);
                            let span_idx = spans.len();
                            spans.push(IndexedScopeSpan {
                                active_start: next_line,
                                active_end: u32::MAX,
                                line_0: p.line_0,
                                label: p.label,
                                depth,
                                kind: p.kind,
                            });
                            stack.push(StackTag::Block {
                                open_depth: depth_before,
                                span_idx,
                            });
                        } else {
                            pending = Some(p);
                        }
                    }
                }
                BraceEvent::Close => {
                    brace_depth = brace_depth.saturating_sub(1);
                    while matches!(
                        stack.last(),
                        Some(StackTag::Block { open_depth, .. }) if *open_depth >= brace_depth
                    ) {
                        if let Some(StackTag::Block { span_idx, .. }) = stack.pop() {
                            spans[span_idx].active_end = next_line;
                        }
                    }
                }
                BraceEvent::Semicolon => {
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.expected_depth == brace_depth)
                    {
                        pending = None;
                    }
                }
            }
        }
    }

    spans
}

/// Single-pass Python scope indexer matching [`compute_python_scopes`] exactly across every line.
fn index_python_scopes(source: &str) -> Vec<IndexedScopeSpan> {
    let mut spans: Vec<IndexedScopeSpan> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut triple_quote: Option<&'static str> = None;
    let mut paren_depth: usize = 0;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let in_string_before = triple_quote.is_some();
        let paren_before = paren_depth;
        let trimmed = line.trim();

        if !in_string_before && !trimmed.is_empty() && !trimmed.starts_with('#') {
            let indent = python_indent_columns(line);
            if paren_before == 0 {
                while stack.last().is_some_and(|&(top_ind, _)| top_ind >= indent) {
                    if let Some((_, span_idx)) = stack.pop() {
                        // Python pops scopes on `line_0 == top_visible_line`, so `active_end = line_0`.
                        spans[span_idx].active_end = line_0;
                    }
                }
                if let Some(kind) = classify_python_header(trimmed) {
                    let depth = u8::try_from(stack.len()).unwrap_or(u8::MAX);
                    let span_idx = spans.len();
                    spans.push(IndexedScopeSpan {
                        active_start: line_0.saturating_add(1),
                        active_end: u32::MAX,
                        line_0,
                        label: truncate_label(trimmed),
                        depth,
                        kind,
                    });
                    stack.push((indent, span_idx));
                }
            }
        }

        update_python_multiline_state(line, &mut triple_quote, &mut paren_depth);
    }

    spans
}

/// Single-pass brace-language scope indexer matching [`compute_brace_scopes`] exactly across every line.
fn index_brace_scopes(source: &str, normalized_lang: &str) -> Vec<IndexedScopeSpan> {
    struct PendingHeader {
        line_0: u32,
        label: String,
        kind: StickyScopeKind,
        expected_depth: usize,
    }

    let allow_backtick_strings = matches!(
        normalized_lang,
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" | "go" | "golang"
    );

    let mut spans: Vec<IndexedScopeSpan> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut pending: Option<PendingHeader> = None;
    let mut brace_depth: usize = 0;
    let mut in_block_comment = false;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        if !in_block_comment
            && !trimmed.starts_with("//")
            && let Some(kind) = classify_brace_header(trimmed)
        {
            pending = Some(PendingHeader {
                line_0,
                label: truncate_label(trimmed),
                kind,
                expected_depth: brace_depth,
            });
        }

        let events = scan_brace_events(line, &mut in_block_comment, allow_backtick_strings);
        let next_line = line_0.saturating_add(1);
        for event in events {
            match event {
                BraceEvent::Open => {
                    let depth_before = brace_depth;
                    brace_depth = brace_depth.saturating_add(1);
                    if let Some(p) = pending.take() {
                        if p.expected_depth == depth_before {
                            let depth = u8::try_from(stack.len()).unwrap_or(u8::MAX);
                            let span_idx = spans.len();
                            spans.push(IndexedScopeSpan {
                                active_start: next_line,
                                active_end: u32::MAX,
                                line_0: p.line_0,
                                label: p.label,
                                depth,
                                kind: p.kind,
                            });
                            stack.push((depth_before, span_idx));
                        } else {
                            pending = Some(p);
                        }
                    }
                }
                BraceEvent::Close => {
                    brace_depth = brace_depth.saturating_sub(1);
                    while stack
                        .last()
                        .is_some_and(|&(open_depth, _)| open_depth >= brace_depth)
                    {
                        if let Some((_, span_idx)) = stack.pop() {
                            spans[span_idx].active_end = next_line;
                        }
                    }
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.expected_depth > brace_depth)
                    {
                        pending = None;
                    }
                }
                BraceEvent::Semicolon => {
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.expected_depth == brace_depth)
                    {
                        pending = None;
                    }
                }
            }
        }
    }

    spans
}

/// Markdown sticky scroll: tracks ATX `#`..`######` headings while skipping fenced code blocks.
fn compute_markdown_scopes(source: &str, top_visible_line: u32) -> Vec<StickyScopeLine> {
    struct MdEntry {
        level: u8,
        line_0: u32,
        label: String,
    }

    let mut stack: Vec<MdEntry> = Vec::new();
    let mut open_fence: Option<(char, usize)> = None;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        if line_0 >= top_visible_line {
            break;
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let leading_spaces = count_leading_spaces(line);

        if let Some((fence_ch, fence_len)) = open_fence {
            if leading_spaces <= 3 && is_closing_fence(line.trim_start(), fence_ch, fence_len) {
                open_fence = None;
            }
            continue;
        }

        if leading_spaces <= 3
            && let Some(fence) = parse_opening_fence(line.trim_start())
        {
            open_fence = Some(fence);
            continue;
        }

        if leading_spaces <= 3
            && let Some((level, heading_text)) = parse_markdown_atx_heading(line.trim_start())
        {
            while stack.last().is_some_and(|top| top.level >= level) {
                stack.pop();
            }
            let hashes = "#".repeat(usize::from(level));
            let formatted = if heading_text.is_empty() {
                hashes
            } else {
                format!("{hashes} {heading_text}")
            };
            stack.push(MdEntry {
                level,
                line_0,
                label: truncate_label(&formatted),
            });
        }
    }

    stack
        .into_iter()
        .enumerate()
        .map(|(depth_idx, entry)| StickyScopeLine {
            line_0: entry.line_0,
            label: entry.label,
            depth: u8::try_from(depth_idx).unwrap_or(u8::MAX),
            kind: StickyScopeKind::Heading,
        })
        .collect()
}

/// Counts leading ASCII spaces (up to stopping at the first non-space byte).
fn count_leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b' ').count()
}

/// Parses a CommonMark opening code fence (3+ `` ` `` or `~`).
fn parse_opening_fence(trimmed_start: &str) -> Option<(char, usize)> {
    let first = trimmed_start.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed_start.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let rest = &trimmed_start[count..];
    // CommonMark forbids backticks in the info string of a backtick fence.
    if first == '`' && rest.contains('`') {
        return None;
    }
    Some((first, count))
}

/// Returns `true` when `trimmed_start` closes an active code fence.
fn is_closing_fence(trimmed_start: &str, fence_ch: char, min_len: usize) -> bool {
    let count = trimmed_start.chars().take_while(|&c| c == fence_ch).count();
    if count < min_len {
        return false;
    }
    trimmed_start[count..].trim().is_empty()
}

/// Parses a CommonMark ATX heading (`#`..`######` followed by whitespace or end-of-line).
fn parse_markdown_atx_heading(trimmed_start: &str) -> Option<(u8, String)> {
    let hash_count = trimmed_start.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hash_count) {
        return None;
    }
    let after_hashes = &trimmed_start[hash_count..];
    if !after_hashes.is_empty() && !after_hashes.starts_with([' ', '\t']) {
        return None;
    }
    let body = strip_closing_atx_hashes(after_hashes.trim());
    let level = u8::try_from(hash_count).ok()?;
    Some((level, body.to_owned()))
}

/// Strips optional CommonMark closing `#` sequence preceded by whitespace.
fn strip_closing_atx_hashes(text: &str) -> &str {
    let trimmed = text.trim_end();
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() < trimmed.len()
        && (without_hashes.is_empty() || without_hashes.ends_with([' ', '\t']))
    {
        without_hashes.trim_end()
    } else {
        trimmed
    }
}

/// Typst sticky scroll: tracks `=`..`======` headings and `#let`/`#show` brace blocks.
fn compute_typst_scopes(source: &str, top_visible_line: u32) -> Vec<StickyScopeLine> {
    enum TypstEntry {
        Heading {
            level: u8,
            line_0: u32,
            label: String,
        },
        Block {
            open_depth: usize,
            line_0: u32,
            label: String,
            kind: StickyScopeKind,
        },
    }

    struct PendingTypstBlock {
        line_0: u32,
        label: String,
        kind: StickyScopeKind,
        expected_depth: usize,
    }

    let mut stack: Vec<TypstEntry> = Vec::new();
    let mut pending: Option<PendingTypstBlock> = None;
    let mut brace_depth: usize = 0;
    let mut in_block_comment = false;
    let mut open_raw_ticks: Option<usize> = None;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        if line_0 >= top_visible_line {
            break;
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        // Handle multi-line raw blocks (``` ... ```) cleanly.
        if let Some(ticks) = open_raw_ticks {
            if contains_closing_backticks(trimmed, ticks) {
                open_raw_ticks = None;
            }
            continue;
        }
        if !in_block_comment && let Some(ticks) = starts_typst_raw_fence(trimmed) {
            if !has_inline_closing_backticks(trimmed, ticks) {
                open_raw_ticks = Some(ticks);
            }
            continue;
        }

        // Top-level Typst heading (`= Title`, `== Section`, ...).
        if !in_block_comment
            && brace_depth == 0
            && let Some((level, heading_text)) = parse_typst_heading(trimmed)
        {
            pending = None;
            while let Some(top) = stack.last() {
                match top {
                    TypstEntry::Heading { level: top_lvl, .. } if *top_lvl >= level => {
                        stack.pop();
                    }
                    TypstEntry::Block { .. } => {
                        stack.pop();
                    }
                    TypstEntry::Heading { .. } => break,
                }
            }
            let eqs = "=".repeat(usize::from(level));
            let formatted = if heading_text.is_empty() {
                eqs
            } else {
                format!("{eqs} {heading_text}")
            };
            stack.push(TypstEntry::Heading {
                level,
                line_0,
                label: truncate_label(&formatted),
            });
            continue;
        }

        if !in_block_comment && let Some(kind) = classify_typst_block_header(trimmed) {
            pending = Some(PendingTypstBlock {
                line_0,
                label: truncate_label(trimmed),
                kind,
                expected_depth: brace_depth,
            });
        }

        let events = scan_brace_events(line, &mut in_block_comment, false);
        for event in events {
            match event {
                BraceEvent::Open => {
                    let depth_before = brace_depth;
                    brace_depth = brace_depth.saturating_add(1);
                    if let Some(p) = pending.take() {
                        if p.expected_depth == depth_before {
                            stack.push(TypstEntry::Block {
                                open_depth: depth_before,
                                line_0: p.line_0,
                                label: p.label,
                                kind: p.kind,
                            });
                        } else {
                            pending = Some(p);
                        }
                    }
                }
                BraceEvent::Close => {
                    brace_depth = brace_depth.saturating_sub(1);
                    while matches!(
                        stack.last(),
                        Some(TypstEntry::Block { open_depth, .. }) if *open_depth >= brace_depth
                    ) {
                        stack.pop();
                    }
                }
                BraceEvent::Semicolon => {
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.expected_depth == brace_depth)
                    {
                        pending = None;
                    }
                }
            }
        }
    }

    stack
        .into_iter()
        .enumerate()
        .map(|(depth_idx, entry)| {
            let depth = u8::try_from(depth_idx).unwrap_or(u8::MAX);
            match entry {
                TypstEntry::Heading { line_0, label, .. } => StickyScopeLine {
                    line_0,
                    label,
                    depth,
                    kind: StickyScopeKind::Heading,
                },
                TypstEntry::Block {
                    line_0,
                    label,
                    kind,
                    ..
                } => StickyScopeLine {
                    line_0,
                    label,
                    depth,
                    kind,
                },
            }
        })
        .collect()
}

/// Checks whether a trimmed Typst line opens a raw block with 3+ backticks.
fn starts_typst_raw_fence(trimmed: &str) -> Option<usize> {
    let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
    (ticks >= 3).then_some(ticks)
}

/// Checks whether an opening Typst raw fence closes on the very same line.
fn has_inline_closing_backticks(trimmed: &str, ticks: usize) -> bool {
    let after_open = &trimmed[ticks..];
    contains_closing_backticks(after_open, ticks)
}

/// Checks whether `text` contains a run of at least `ticks` consecutive backticks.
fn contains_closing_backticks(text: &str, ticks: usize) -> bool {
    let mut run = 0usize;
    for b in text.bytes() {
        if b == b'`' {
            run += 1;
            if run >= ticks {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Parses a Typst heading line (`=`..`======` followed by whitespace).
fn parse_typst_heading(trimmed: &str) -> Option<(u8, &str)> {
    let eq_count = trimmed.bytes().take_while(|&b| b == b'=').count();
    if !(1..=6).contains(&eq_count) {
        return None;
    }
    let after = &trimmed[eq_count..];
    if !after.starts_with([' ', '\t']) {
        return None;
    }
    let level = u8::try_from(eq_count).ok()?;
    Some((level, after.trim()))
}

/// Classifies a Typst `#let` or `#show` block header line.
fn classify_typst_block_header(trimmed: &str) -> Option<StickyScopeKind> {
    if let Some(rest) = trimmed.strip_prefix("#let ") {
        let name_part = rest.split('=').next().unwrap_or(rest).trim();
        if name_part.contains('(') {
            return Some(StickyScopeKind::Function);
        }
        return Some(StickyScopeKind::Block);
    }
    if trimmed.starts_with("#show ") {
        return Some(StickyScopeKind::Block);
    }
    None
}

/// Python sticky scroll: indentation-based scope tracking for `class`, `def`, and `async def`.
fn compute_python_scopes(source: &str, top_visible_line: u32) -> Vec<StickyScopeLine> {
    struct PyEntry {
        indent: usize,
        line_0: u32,
        label: String,
        kind: StickyScopeKind,
    }

    let mut stack: Vec<PyEntry> = Vec::new();
    let mut triple_quote: Option<&'static str> = None;
    let mut paren_depth: usize = 0;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        if line_0 > top_visible_line {
            break;
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let in_string_before = triple_quote.is_some();
        let paren_before = paren_depth;
        let trimmed = line.trim();

        if !in_string_before && !trimmed.is_empty() && !trimmed.starts_with('#') {
            let indent = python_indent_columns(line);
            if paren_before == 0 {
                while stack.last().is_some_and(|top| top.indent >= indent) {
                    stack.pop();
                }
            }
            if line_0 < top_visible_line
                && paren_before == 0
                && let Some(kind) = classify_python_header(trimmed)
            {
                stack.push(PyEntry {
                    indent,
                    line_0,
                    label: truncate_label(trimmed),
                    kind,
                });
            }
        }

        if line_0 < top_visible_line {
            update_python_multiline_state(line, &mut triple_quote, &mut paren_depth);
        }
    }

    stack
        .into_iter()
        .enumerate()
        .map(|(depth_idx, entry)| StickyScopeLine {
            line_0: entry.line_0,
            label: entry.label,
            depth: u8::try_from(depth_idx).unwrap_or(u8::MAX),
            kind: entry.kind,
        })
        .collect()
}

/// Computes leading indentation in spaces (tabs expanded to 4 columns).
fn python_indent_columns(line: &str) -> usize {
    let mut cols = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += 4,
            _ => break,
        }
    }
    cols
}

/// Classifies a Python scope header (`class`, `def`, `async def`).
fn classify_python_header(trimmed: &str) -> Option<StickyScopeKind> {
    if trimmed.starts_with("class ") {
        Some(StickyScopeKind::TypeDef)
    } else if trimmed.starts_with("def ") || trimmed.starts_with("async def ") {
        Some(StickyScopeKind::Function)
    } else {
        None
    }
}

/// Updates Python triple-quoted string and delimiter nesting state across a single line.
fn update_python_multiline_state(
    line: &str,
    triple_quote: &mut Option<&'static str>,
    paren_depth: &mut usize,
) {
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if let Some(delim) = *triple_quote {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i..].starts_with(delim.as_bytes()) {
                *triple_quote = None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }

        match bytes[i] {
            b'#' => break,
            b'"' | b'\'' => {
                let quote = bytes[i];
                let delim = if quote == b'"' { "\"\"\"" } else { "'''" };
                if bytes[i..].starts_with(delim.as_bytes()) {
                    *triple_quote = Some(delim);
                    i += 3;
                } else {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' {
                            i += 2;
                        } else if bytes[i] == quote {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                }
            }
            b'(' | b'[' | b'{' => {
                *paren_depth = paren_depth.saturating_add(1);
                i += 1;
            }
            b')' | b']' | b'}' => {
                *paren_depth = paren_depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// Brace-based language sticky scroll (Rust, JS/TS, C/C++, Java, Go, C#, etc.).
fn compute_brace_scopes(
    source: &str,
    top_visible_line: u32,
    normalized_lang: &str,
) -> Vec<StickyScopeLine> {
    struct BraceEntry {
        open_depth: usize,
        line_0: u32,
        label: String,
        kind: StickyScopeKind,
    }

    struct PendingHeader {
        line_0: u32,
        label: String,
        kind: StickyScopeKind,
        expected_depth: usize,
    }

    let allow_backtick_strings = matches!(
        normalized_lang,
        "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" | "go" | "golang"
    );

    let mut stack: Vec<BraceEntry> = Vec::new();
    let mut pending: Option<PendingHeader> = None;
    let mut brace_depth: usize = 0;
    let mut in_block_comment = false;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        if line_0 >= top_visible_line {
            break;
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        if !in_block_comment
            && !trimmed.starts_with("//")
            && let Some(kind) = classify_brace_header(trimmed)
        {
            pending = Some(PendingHeader {
                line_0,
                label: truncate_label(trimmed),
                kind,
                expected_depth: brace_depth,
            });
        }

        let events = scan_brace_events(line, &mut in_block_comment, allow_backtick_strings);
        for event in events {
            match event {
                BraceEvent::Open => {
                    let depth_before = brace_depth;
                    brace_depth = brace_depth.saturating_add(1);
                    if let Some(p) = pending.take() {
                        if p.expected_depth == depth_before {
                            stack.push(BraceEntry {
                                open_depth: depth_before,
                                line_0: p.line_0,
                                label: p.label,
                                kind: p.kind,
                            });
                        } else {
                            pending = Some(p);
                        }
                    }
                }
                BraceEvent::Close => {
                    brace_depth = brace_depth.saturating_sub(1);
                    while stack
                        .last()
                        .is_some_and(|top| top.open_depth >= brace_depth)
                    {
                        stack.pop();
                    }
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.expected_depth > brace_depth)
                    {
                        pending = None;
                    }
                }
                BraceEvent::Semicolon => {
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.expected_depth == brace_depth)
                    {
                        pending = None;
                    }
                }
            }
        }
    }

    stack
        .into_iter()
        .enumerate()
        .map(|(depth_idx, entry)| StickyScopeLine {
            line_0: entry.line_0,
            label: entry.label,
            depth: u8::try_from(depth_idx).unwrap_or(u8::MAX),
            kind: entry.kind,
        })
        .collect()
}

/// Classifies a brace-language scope declaration header after peeling common modifiers.
fn classify_brace_header(trimmed: &str) -> Option<StickyScopeKind> {
    let mut rest = trimmed;
    loop {
        if let Some(after) = strip_pub_visibility(rest) {
            rest = after;
            continue;
        }
        if let Some(after) = strip_extern_qualifier(rest) {
            rest = after;
            continue;
        }
        if let Some(after) = strip_leading_modifier(rest) {
            rest = after;
            continue;
        }
        break;
    }

    if rest.starts_with("mod ") || rest.starts_with("namespace ") {
        Some(StickyScopeKind::Module)
    } else if rest.starts_with("impl ") || rest.starts_with("impl<") {
        Some(StickyScopeKind::ImplBlock)
    } else if rest.starts_with("struct ")
        || rest.starts_with("enum ")
        || rest.starts_with("trait ")
        || rest.starts_with("class ")
        || rest.starts_with("interface ")
        || rest.starts_with("union ")
        || rest.starts_with("record ")
        || rest.starts_with("protocol ")
    {
        Some(StickyScopeKind::TypeDef)
    } else if rest.starts_with("fn ") || rest.starts_with("function ") || rest.starts_with("func ")
    {
        Some(StickyScopeKind::Function)
    } else {
        None
    }
}

/// Strips Rust `pub` or `pub(...)` visibility prefix.
fn strip_pub_visibility(s: &str) -> Option<&str> {
    let after = s.strip_prefix("pub")?;
    if let Some(after_paren) = after.strip_prefix('(') {
        let close = after_paren.find(')')?;
        let remainder = after_paren[close + 1..].trim_start();
        return Some(remainder);
    }
    if after.starts_with([' ', '\t']) {
        return Some(after.trim_start());
    }
    None
}

/// Strips `extern` or `extern "ABI"` qualifier.
fn strip_extern_qualifier(s: &str) -> Option<&str> {
    let after = s.strip_prefix("extern ")?.trim_start();
    if let Some(quoted) = after.strip_prefix('"')
        && let Some(end_quote) = quoted.find('"')
    {
        return Some(quoted[end_quote + 1..].trim_start());
    }
    Some(after)
}

/// Strips a single leading keyword modifier such as `async`, `unsafe`, `export`, or `public`.
fn strip_leading_modifier(s: &str) -> Option<&str> {
    const MODIFIERS: &[&str] = &[
        "async ",
        "unsafe ",
        "const ",
        "export ",
        "default ",
        "declare ",
        "public ",
        "private ",
        "protected ",
        "internal ",
        "static ",
        "abstract ",
        "final ",
        "sealed ",
        "override ",
        "virtual ",
        "inline ",
        "partial ",
    ];
    for modifier in MODIFIERS {
        if let Some(rest) = s.strip_prefix(modifier) {
            return Some(rest.trim_start());
        }
    }
    None
}

/// Structural token emitted by [`scan_brace_events`].
#[derive(Clone, Copy)]
enum BraceEvent {
    Open,
    Close,
    Semicolon,
}

/// Scans a single source line for `{`, `}`, and `;` outside strings and comments.
fn scan_brace_events(
    line: &str,
    in_block_comment: &mut bool,
    allow_backtick_strings: bool,
) -> Vec<BraceEvent> {
    let mut events = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if *in_block_comment {
            if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => break,
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                *in_block_comment = true;
                i += 2;
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'`' if allow_backtick_strings => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'`' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            b'\'' => {
                if let Some(end) = match_single_quoted_literal(line, i) {
                    i = end;
                } else {
                    i += 1;
                }
            }
            b'{' => {
                events.push(BraceEvent::Open);
                i += 1;
            }
            b'}' => {
                events.push(BraceEvent::Close);
                i += 1;
            }
            b';' => {
                events.push(BraceEvent::Semicolon);
                i += 1;
            }
            _ => i += 1,
        }
    }

    events
}

/// If `line[quote_idx]` starts a single-quoted char or string literal (not a Rust lifetime
/// or English apostrophe), returns the byte index immediately past its closing quote.
fn match_single_quoted_literal(line: &str, quote_idx: usize) -> Option<usize> {
    let prev = line[..quote_idx].chars().next_back();
    if prev.is_some_and(|c| c.is_alphanumeric() || c == '&' || c == '<') {
        return None;
    }

    let after = &line[quote_idx + 1..];
    let mut chars = after.char_indices();
    let (_, first) = chars.next()?;
    if first == '\n' || first == '\r' {
        return None;
    }

    // Escaped char literal like `'\n'` or `'\''` or JS `'it\'s'`.
    if first == '\\' {
        let mut escaped = false;
        for (rel, ch) in after.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
            } else if ch == '\'' {
                return Some(quote_idx + 1 + rel + 1);
            }
        }
        return None;
    }

    // Single-character literal `'x'` (including `'{'` or `'}'`).
    if let Some((second_rel, '\'')) = chars.next() {
        return Some(quote_idx + 1 + second_rel + 1);
    }

    // Reject Rust lifetimes / loop labels (`'a,`, `'a>`, `'outer:`).
    if first.is_ascii_alphabetic() || first == '_' {
        let ident_end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let follower = after[ident_end..].chars().next();
        if matches!(
            follower,
            None | Some('>' | ',' | '+' | ':' | ')' | ']' | ';' | '{')
        ) {
            return None;
        }
    }

    // Single-quoted JS/SQL/etc. string on the same line, rejecting a second Rust lifetime
    // whose quote is immediately followed by an identifier character (e.g. `'a + 'b`).
    let mut escaped = false;
    for (rel, ch) in after.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == '\'' {
            let after_close = &after[rel + 1..];
            if after_close
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return None;
            }
            return Some(quote_idx + 1 + rel + 1);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_empty_at_top_of_file_or_zero_max_lines() {
        let src = "# Title\n## Section\nBody\n";
        assert!(compute_sticky_scopes(src, "markdown", 0, 5).is_empty());
        assert!(compute_sticky_scopes(src, "markdown", 2, 0).is_empty());
        assert!(compute_sticky_scopes("", "rust", 4, 5).is_empty());
    }

    #[test]
    fn markdown_tracks_heading_hierarchy_and_skips_fenced_blocks() {
        let md = "\
# Chapter One
Intro paragraph.
```markdown
# Not A Real Heading
## Also Ignored
```
## Section 1.1
~~~md
### Still Inside Tilde Fence
~~~
### Detail A
Body line under Detail A.
## Section 1.2
Body line under Section 1.2.
";

        let scopes_a = compute_sticky_scopes(md, "md", 11, 5);
        assert_eq!(
            scopes_a,
            vec![
                StickyScopeLine {
                    line_0: 0,
                    label: "# Chapter One".to_owned(),
                    depth: 0,
                    kind: StickyScopeKind::Heading,
                },
                StickyScopeLine {
                    line_0: 6,
                    label: "## Section 1.1".to_owned(),
                    depth: 1,
                    kind: StickyScopeKind::Heading,
                },
                StickyScopeLine {
                    line_0: 10,
                    label: "### Detail A".to_owned(),
                    depth: 2,
                    kind: StickyScopeKind::Heading,
                },
            ]
        );

        let scopes_b = compute_sticky_scopes(md, "markdown", 13, 5);
        assert_eq!(scopes_b.len(), 2);
        assert_eq!(scopes_b[0].label, "# Chapter One");
        assert_eq!(scopes_b[1].label, "## Section 1.2");
        assert_eq!(scopes_b[1].depth, 1);
    }

    #[test]
    fn typst_tracks_headings_and_let_show_blocks() {
        let typ = "\
= Introduction
== Methods
#let render(items) = {
  let x = 1
  items
}
#show heading: it => {
  set text(weight: \"bold\")
  it
}
Final paragraph.
";

        let inside_let = compute_sticky_scopes(typ, "typst", 4, 5);
        assert_eq!(inside_let.len(), 3);
        assert_eq!(inside_let[0].label, "= Introduction");
        assert_eq!(inside_let[0].kind, StickyScopeKind::Heading);
        assert_eq!(inside_let[1].label, "== Methods");
        assert_eq!(inside_let[1].kind, StickyScopeKind::Heading);
        assert_eq!(inside_let[2].label, "#let render(items) = {");
        assert_eq!(inside_let[2].kind, StickyScopeKind::Function);
        assert_eq!(inside_let[2].depth, 2);

        let inside_show = compute_sticky_scopes(typ, "typ", 8, 5);
        assert_eq!(inside_show.len(), 3);
        assert_eq!(inside_show[2].label, "#show heading: it => {");
        assert_eq!(inside_show[2].kind, StickyScopeKind::Block);

        let after_blocks = compute_sticky_scopes(typ, "typst", 10, 5);
        assert_eq!(after_blocks.len(), 2);
        assert_eq!(after_blocks[0].label, "= Introduction");
        assert_eq!(after_blocks[1].label, "== Methods");
    }

    #[test]
    fn rust_tracks_nested_mod_impl_fn_and_ignores_strings_comments_and_lifetimes() {
        let rs = "\
pub mod engine {
    pub struct Runner<'a> {
        name: &'a str,
    }
    impl<'a> Runner<'a> {
        pub async fn execute<'b>(&mut self, tag: &'b str) {
            let fake = \"not a closing } brace\"; // also }
            let ch = '}';
            println!(\"{} {}\", self.name, tag);
        }
    }
}
";

        let scopes = compute_sticky_scopes(rs, "rust", 8, 5);
        assert_eq!(scopes.len(), 3);
        assert_eq!(scopes[0].line_0, 0);
        assert_eq!(scopes[0].kind, StickyScopeKind::Module);
        assert_eq!(scopes[0].depth, 0);
        assert_eq!(scopes[1].line_0, 4);
        assert_eq!(scopes[1].kind, StickyScopeKind::ImplBlock);
        assert_eq!(scopes[1].depth, 1);
        assert_eq!(scopes[2].line_0, 5);
        assert_eq!(scopes[2].kind, StickyScopeKind::Function);
        assert_eq!(scopes[2].depth, 2);

        // Capping `max_lines` keeps the innermost scopes in outer-to-inner order.
        let capped = compute_sticky_scopes(rs, "rust", 8, 2);
        assert_eq!(capped.len(), 2);
        assert_eq!(capped[0].kind, StickyScopeKind::ImplBlock);
        assert_eq!(capped[1].kind, StickyScopeKind::Function);
    }

    #[test]
    fn python_tracks_class_and_def_indentation_scopes() {
        let py = "\
class Pipeline:
    \"\"\"
    def not_a_real_method():
        pass
    \"\"\"
    async def run(
        self,
        retries: int,
    ):
        total = retries + 1
        return total

    def shutdown(self):
        return None
";

        let inside_run = compute_sticky_scopes(py, "python", 10, 5);
        assert_eq!(inside_run.len(), 2);
        assert_eq!(inside_run[0].line_0, 0);
        assert_eq!(inside_run[0].label, "class Pipeline:");
        assert_eq!(inside_run[0].kind, StickyScopeKind::TypeDef);
        assert_eq!(inside_run[1].line_0, 5);
        assert_eq!(inside_run[1].label, "async def run(");
        assert_eq!(inside_run[1].kind, StickyScopeKind::Function);

        // At line 12 (`def shutdown`), `run` is closed, leaving only `class Pipeline:`.
        let at_shutdown = compute_sticky_scopes(py, "py", 12, 5);
        assert_eq!(at_shutdown.len(), 1);
        assert_eq!(at_shutdown[0].label, "class Pipeline:");

        // Inside `shutdown` at line 13, both `Pipeline` and `shutdown` are active.
        let inside_shutdown = compute_sticky_scopes(py, "python", 13, 5);
        assert_eq!(inside_shutdown.len(), 2);
        assert_eq!(inside_shutdown[1].label, "def shutdown(self):");
    }

    #[test]
    fn truncates_long_labels_cleanly_at_88_chars() {
        let long_name = "a".repeat(120);
        let md = format!("# {long_name}\nbody\n");
        let scopes = compute_sticky_scopes(&md, "md", 1, 5);
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0].label.chars().count(), MAX_LABEL_CHARS);
        assert!(scopes[0].label.ends_with('…'));
    }

    #[test]
    fn sticky_scope_index_matches_direct_scan_across_every_line_and_language() {
        let fixtures = [
            (
                "markdown",
                "# Top\nintro\n```rust\n# Not a heading\n```\n## Sub\nbody\n### Deep\ntext\n## Next\nend\n",
            ),
            (
                "typst",
                "= Intro\n== Methods\n#let render(items) =\n{\n  let x = 1\n  x\n}\n#let one_line(a) = { a }\n#show heading: it => {\n  it\n}\nafter\n",
            ),
            (
                "python",
                "class Pipeline:\n    \"\"\"\n    def fake():\n        pass\n    \"\"\"\n    async def run(\n        self,\n        retries: int,\n    ):\n        total = retries + 1\n        return total\n\n    def shutdown(self):\n        return None\n\ntop_level = 1\n",
            ),
            (
                "rust",
                "pub mod engine {\n    pub struct Runner<'a> {\n        name: &'a str,\n    }\n    impl<'a> Runner<'a> {\n        pub async fn execute<'b>(&mut self, tag: &'b str) {\n            let fake = \"}\"; // }\n            println!(\"{}\", tag);\n        }\n        fn one_liner() { let _ = 1; }\n    }\n}\n",
            ),
        ];

        for (lang, src) in fixtures {
            let index = StickyScopeIndex::build(src, lang);
            let total_lines = src.split('\n').count() as u32;
            for top in 0..=(total_lines + 2) {
                for max_lines in [0, 1, 2, 4, 8] {
                    assert_eq!(
                        index.scopes_at(top, max_lines),
                        compute_sticky_scopes(src, lang, top, max_lines),
                        "StickyScopeIndex mismatch for lang={lang} top={top} max_lines={max_lines}"
                    );
                }
            }
        }
    }
}
