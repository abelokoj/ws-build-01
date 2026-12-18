#![forbid(unsafe_code)]
//! Interactive VS Code + Tinymist scrollable hover widget for Typst documents.
//!
//! Provides:
//! - [`TypstHoverState`]: Reactive hover anchor, sticky pointer-bridge state, pin/expand toggles,
//!   symbol metadata, Tinymist Periscope payload, and optional inline color swatch.
//! - [`schedule_hover_dismiss`]: VS Code `editor.hover.sticky = true` delayed auto-hide using NSH's
//!   `spawn` + `timer` runtime with monotonic sequence cancellation.
//! - [`compute_hover_card_rect`]: Pure viewport-aware placement (prefers below the hovered token,
//!   flips above when overflowing the bottom margin, and clamps cleanly inside the viewport).
//! - [`parse_hover_document`]: Structured Markdown parser extracting evaluated values, fenced Typst
//!   signatures, parameter lists, prose blocks, tidy doc comments, and runnable Typst examples.
//! - [`typst_hover_widget`]: Smooth-scrolling floating hover card with pointer bridge, pin/expand
//!   controls, live evaluated value banner, Periscope SVG preview, interactive example Copy/Insert
//!   cards, and a VS Code action footer bar (Go to Definition, Peek Definition, Find References,
//!   Copy Docs).

use std::time::Duration;

use ecclesia_typst::{LspColorInfo, LspHoverInfo, PackageHoverInfo, PackageVersionStatus};
use ecclesia_ui::controls::{bar_tooltip, close_x_button, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::color::Rgba;
use nsh_core::element::{AdaptiveColor, BorderCurve, View};
use nsh_core::prelude::*;

/// Compact hover card width in logical points.
const COMPACT_CARD_WIDTH: f32 = 460.0;
/// Compact hover card maximum height in logical points.
const COMPACT_CARD_MAX_HEIGHT: f32 = 380.0;
/// Expanded hover card width in logical points.
const EXPANDED_CARD_WIDTH: f32 = 580.0;
/// Expanded hover card maximum height in logical points.
const EXPANDED_CARD_MAX_HEIGHT: f32 = 520.0;
/// Outer invisible pointer-bridge padding around the card so diagonal mouse movement across the
/// gap between the hovered code token and the hover card never drops focus.
const POINTER_BRIDGE_PAD_PX: f32 = 6.0;
/// Vertical clearance in logical points between the hovered token line and the hover card.
const HOVER_ANCHOR_GAP_PX: f32 = 4.0;
/// Horizontal viewport safety margin in logical points.
const VIEWPORT_EDGE_MARGIN_X: f32 = 12.0;
/// Top viewport safety margin in logical points.
const VIEWPORT_TOP_MARGIN: f32 = 12.0;
/// Bottom viewport safety margin in logical points (clears status bar).
const VIEWPORT_BOTTOM_MARGIN: f32 = 24.0;
/// Sticky hover dismiss delay in milliseconds after the pointer leaves the hover card.
const HOVER_DISMISS_DELAY_MS: u64 = 220;
/// Combined vertical chrome height (header + action footer) subtracted from card max height for
/// the inner scrollable documentation body.
const CARD_CHROME_VERTICAL_PX: f32 = 78.0;

// =============================================================================
// State & Sticky Dismiss Scheduling
// =============================================================================

/// Reactive state backing [`typst_hover_widget`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TypstHoverState {
    /// Whether the hover tooltip card is currently visible.
    pub open: bool,
    /// Whether the hover card is pinned so it stays open while editing or scrolling.
    pub pinned: bool,
    /// Whether the hover card is expanded to the wider/taller reading layout (`580 x 520`).
    pub expanded: bool,
    /// Whether the mouse pointer is currently inside the hover card or its pointer bridge.
    pub pointer_inside: bool,
    /// Monotonic dismiss sequence used to cancel superseded auto-dismiss timers.
    pub dismiss_seq: u64,
    /// Horizontal anchor coordinate (left edge of hovered token) in window logical points.
    pub x: f32,
    /// Vertical anchor coordinate (top edge of hovered token) in window logical points.
    pub y: f32,
    /// Rendered line height of the hovered editor token in logical points.
    pub anchor_line_height: f32,
    /// Hovered symbol or command display name (e.g. `"#figure"`, `"#set page"`).
    pub symbol_name: String,
    /// Symbol kind label displayed in the header badge (`"Rule"`, `"Function"`, `"Keyword"`,
    /// `"Math"`, `"Symbol"`, `"Typst"`).
    pub symbol_kind: String,
    /// Hover documentation payload and optional Tinymist Periscope SVG data URI.
    pub info: LspHoverInfo,
    /// Optional inline RGBA color swatch `(r, g, b, a)` with channels in `0.0..=1.0`.
    pub color_swatch: Option<(f32, f32, f32, f32)>,
    /// Rich VS Code Tinymist-parity package metadata when hovering `"@preview/..."` or `"@local/..."`.
    pub package_info: Option<PackageHoverInfo>,
    /// 0-based source line of the hovered token for navigation actions.
    pub source_line: u32,
    /// 0-based UTF-16 source column of the hovered token for navigation actions.
    pub source_col: u32,
}

impl TypstHoverState {
    /// Attaches an [`LspColorInfo`] color swatch to this hover card state.
    pub fn set_lsp_color(&mut self, color_info: Option<LspColorInfo>) {
        self.color_swatch = color_info.map(|c| (c.red, c.green, c.blue, c.alpha));
    }
}

/// Schedules a VS Code-style sticky auto-dismiss (`editor.hover.sticky = true`) after `delay_ms`.
///
/// Bumps `dismiss_seq` and spawns a task on the NSH async runtime that sleeps for `delay_ms`
/// using `nsh_core::prelude::timer`, closing `open = false` only if `dismiss_seq` still matches
/// and neither `pointer_inside` nor `pinned` is true.
pub fn schedule_hover_dismiss(state: Signal<TypstHoverState>, delay_ms: u64) {
    let mut expected_seq = 0u64;
    let mut should_schedule = false;
    state.update(|h| {
        h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
        expected_seq = h.dismiss_seq;
        should_schedule = h.open && !h.pinned && !h.pointer_inside;
    });
    if !should_schedule {
        return;
    }
    spawn(async move {
        timer(Duration::from_millis(delay_ms)).await;
        state.update(|h| {
            if h.dismiss_seq == expected_seq && !h.pointer_inside && !h.pinned {
                h.open = false;
            }
        });
    });
}

// =============================================================================
// Viewport-Aware Positioning
// =============================================================================

/// Computes viewport-clamped `(left, top, placed_above)` coordinates for the hover card.
///
/// Attempts placement below the hovered token (`anchor_y + anchor_line_h + 4.0`). When that
/// overflows `viewport_h - 24.0` and there is room above (`anchor_y - card_h - 4.0`), flips above
/// the line. Both coordinates are clamped cleanly inside the visible viewport.
#[must_use]
pub fn compute_hover_card_rect(
    anchor_x: f32,
    anchor_y: f32,
    anchor_line_h: f32,
    card_w: f32,
    card_h: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32, bool) {
    let ax = if anchor_x.is_finite() {
        anchor_x
    } else {
        VIEWPORT_EDGE_MARGIN_X
    };
    let ay = if anchor_y.is_finite() {
        anchor_y
    } else {
        VIEWPORT_TOP_MARGIN
    };
    let line_h = if anchor_line_h.is_finite() && anchor_line_h > 0.0 {
        anchor_line_h
    } else {
        20.0
    };
    let cw = if card_w.is_finite() && card_w > 0.0 {
        card_w
    } else {
        COMPACT_CARD_WIDTH
    };
    let ch = if card_h.is_finite() && card_h > 0.0 {
        card_h
    } else {
        COMPACT_CARD_MAX_HEIGHT
    };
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

    let below_top = ay + line_h + HOVER_ANCHOR_GAP_PX;
    let above_top = ay - ch - HOVER_ANCHOR_GAP_PX;
    let max_bottom = (vh - VIEWPORT_BOTTOM_MARGIN).max(VIEWPORT_TOP_MARGIN);

    let (raw_top, placed_above) = if below_top + ch <= max_bottom {
        (below_top, false)
    } else if above_top >= VIEWPORT_TOP_MARGIN {
        (above_top, true)
    } else {
        let space_above = (ay - HOVER_ANCHOR_GAP_PX - VIEWPORT_TOP_MARGIN).max(0.0);
        let space_below = (max_bottom - below_top).max(0.0);
        if space_above > space_below {
            (above_top, true)
        } else {
            (below_top, false)
        }
    };

    let max_left = (vw - cw - VIEWPORT_EDGE_MARGIN_X).max(VIEWPORT_EDGE_MARGIN_X);
    let left = ax.clamp(VIEWPORT_EDGE_MARGIN_X, max_left);
    let max_top = (vh - ch - VIEWPORT_BOTTOM_MARGIN).max(VIEWPORT_TOP_MARGIN);
    let top = raw_top.clamp(VIEWPORT_TOP_MARGIN, max_top);

    (left, top, placed_above)
}

// =============================================================================
// Structured Tinymist / VS Code Markdown Parser
// =============================================================================

/// A single structured content block extracted from Tinymist / VS Code hover Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoverBlock {
    /// Section heading (e.g. `"Parameters"`, `"Example"`).
    Heading(String),
    /// Clean prose paragraph.
    Paragraph(String),
    /// Unordered list item.
    Bullet(String),
    /// Structured function or rule parameter row.
    Param {
        /// Parameter identifier (e.g. `"caption"`, `"..stops"`).
        name: String,
        /// Parameter type annotation (e.g. `"content"`, `"auto | length"`).
        ty: String,
        /// Optional parameter description prose.
        desc: String,
    },
    /// Framed fenced code snippet.
    CodeBlock {
        /// Fence language identifier (e.g. `"typst"`, `"typc"`).
        lang: String,
        /// Verbatim snippet text.
        code: String,
        /// Whether this snippet is an interactive runnable Typst example.
        is_example: bool,
    },
    /// Horizontal rule separator.
    Divider,
}

/// Structured representation of a Typst / Tinymist hover document ready for native rendering.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedHoverDoc {
    /// Primary Typst signature extracted from the first `typst` code fence.
    pub signature: Option<String>,
    /// Live evaluated expression result when an `**Evaluated value**` section is present.
    pub evaluated_value: Option<String>,
    /// Ordered documentation blocks rendered in the scrollable hover body.
    pub blocks: Vec<HoverBlock>,
    /// Extracted runnable Typst example snippets for one-click Copy and Insert actions.
    pub examples: Vec<String>,
}

/// Parses Tinymist / VS Code hover Markdown into a [`ParsedHoverDoc`].
///
/// Falls back to `plain_fallback` whenever `markdown` is empty or strips down to no content
/// (for example when the Markdown only carried an inline base64 Periscope SVG image tag).
#[must_use]
pub fn parse_hover_document(markdown: &str, plain_fallback: &str) -> ParsedHoverDoc {
    let primary = if markdown.trim().is_empty() {
        plain_fallback
    } else {
        markdown
    };

    let mut doc = parse_markdown_body(primary);
    if doc.signature.is_none()
        && doc.evaluated_value.is_none()
        && doc.blocks.is_empty()
        && !plain_fallback.trim().is_empty()
        && primary != plain_fallback
    {
        doc = parse_markdown_body(plain_fallback);
    }
    doc
}

fn parse_markdown_body(input: &str) -> ParsedHoverDoc {
    let mut doc = ParsedHoverDoc::default();
    let mut paragraph_lines: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut fence_char = '`';
    let mut fence_len = 3usize;
    let mut fence_lang = String::new();
    let mut fence_lines: Vec<&str> = Vec::new();
    let mut expect_evaluated_block = false;
    let mut just_captured_evaluated = false;
    let mut in_example_section = false;

    for raw_line in input.lines() {
        let trimmed = raw_line.trim();

        if in_fence {
            if is_closing_fence(trimmed, fence_char, fence_len) {
                let code = fence_lines.join("\n").trim().to_owned();
                let lang = std::mem::take(&mut fence_lang);
                fence_lines.clear();
                in_fence = false;
                commit_fenced_code(
                    &mut doc,
                    lang,
                    code,
                    &mut expect_evaluated_block,
                    &mut just_captured_evaluated,
                    in_example_section,
                );
            } else {
                fence_lines.push(raw_line);
            }
            continue;
        }

        // Opening code fence (``` or ~~~).
        if let Some((fc, flen, lang)) = parse_opening_fence(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut doc.blocks);
            in_fence = true;
            fence_char = fc;
            fence_len = flen;
            fence_lang = lang;
            fence_lines.clear();
            continue;
        }

        // Skip inline Periscope SVG data URI tags (already displayed in the dedicated image frame).
        if is_inline_data_image_line(trimmed) {
            continue;
        }

        // Blank line terminates current paragraph.
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph_lines, &mut doc.blocks);
            continue;
        }

        // Horizontal rule (`---`, `***`, `___`).
        if is_horizontal_rule(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut doc.blocks);
            if just_captured_evaluated && doc.signature.is_none() && doc.blocks.is_empty() {
                just_captured_evaluated = false;
                continue;
            }
            just_captured_evaluated = false;
            if !doc.blocks.is_empty() && !matches!(doc.blocks.last(), Some(HoverBlock::Divider)) {
                doc.blocks.push(HoverBlock::Divider);
            }
            continue;
        }

        // Inline evaluated value fallback if `**Evaluated value**` was followed by non-fenced text.
        if expect_evaluated_block {
            let candidate = clean_inline_markdown(trimmed);
            if !candidate.is_empty() {
                doc.evaluated_value = Some(candidate);
                expect_evaluated_block = false;
                just_captured_evaluated = true;
                continue;
            }
        }
        just_captured_evaluated = false;

        // ATX Markdown heading (`# Heading`, `## Heading`, ...).
        if let Some(heading_raw) = parse_atx_heading(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut doc.blocks);
            let heading = clean_inline_markdown(heading_raw);
            if heading.eq_ignore_ascii_case("evaluated value") {
                expect_evaluated_block = true;
                in_example_section = false;
            } else if !heading.is_empty() {
                in_example_section = is_example_heading(&heading);
                doc.blocks.push(HoverBlock::Heading(heading));
            }
            continue;
        }

        // Standalone bold section label (`**Evaluated value**`, `**Parameters**`, `**Example**`).
        if let Some(bold_label) = parse_standalone_bold_label(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut doc.blocks);
            let cleaned = clean_inline_markdown(bold_label);
            if cleaned.eq_ignore_ascii_case("evaluated value") {
                expect_evaluated_block = true;
                in_example_section = false;
            } else if !cleaned.is_empty() {
                in_example_section = is_example_heading(&cleaned);
                doc.blocks.push(HoverBlock::Heading(cleaned));
            }
            continue;
        }

        // Bullet or parameter list item (`- ...` or `* ...`).
        if let Some(item_rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            flush_paragraph(&mut paragraph_lines, &mut doc.blocks);
            if let Some((name, ty, desc)) = parse_param_bullet(item_rest) {
                doc.blocks.push(HoverBlock::Param { name, ty, desc });
            } else {
                let bullet = clean_inline_markdown(item_rest);
                if !bullet.is_empty() {
                    doc.blocks.push(HoverBlock::Bullet(bullet));
                }
            }
            continue;
        }

        // Strip inline data-URI images embedded mid-line and accumulate prose.
        let cleaned_line = strip_inline_data_images(trimmed);
        if !cleaned_line.is_empty() {
            paragraph_lines.push(cleaned_line);
        }
    }

    // Flush any unclosed fence or trailing paragraph cleanly.
    if in_fence && !fence_lines.is_empty() {
        let code = fence_lines.join("\n").trim().to_owned();
        commit_fenced_code(
            &mut doc,
            fence_lang,
            code,
            &mut expect_evaluated_block,
            &mut just_captured_evaluated,
            in_example_section,
        );
    }
    flush_paragraph(&mut paragraph_lines, &mut doc.blocks);

    // Trim trailing divider if present.
    while matches!(doc.blocks.last(), Some(HoverBlock::Divider)) {
        doc.blocks.pop();
    }

    doc
}

fn commit_fenced_code(
    doc: &mut ParsedHoverDoc,
    lang: String,
    code: String,
    expect_evaluated_block: &mut bool,
    just_captured_evaluated: &mut bool,
    in_example_section: bool,
) {
    if code.is_empty() {
        *expect_evaluated_block = false;
        return;
    }

    if *expect_evaluated_block {
        doc.evaluated_value = Some(code);
        *expect_evaluated_block = false;
        *just_captured_evaluated = true;
        return;
    }

    let typst_lang = is_typst_fence_lang(&lang);
    if doc.signature.is_none() && !in_example_section && (typst_lang || lang.is_empty()) {
        doc.signature = Some(code);
        return;
    }

    let is_example = in_example_section || typst_lang;
    if is_example {
        doc.examples.push(code.clone());
    }
    doc.blocks.push(HoverBlock::CodeBlock {
        lang: if lang.is_empty() && is_example {
            "typst".to_owned()
        } else {
            lang
        },
        code,
        is_example,
    });
}

fn flush_paragraph(lines: &mut Vec<String>, blocks: &mut Vec<HoverBlock>) {
    if lines.is_empty() {
        return;
    }
    let joined = lines.join(" ");
    lines.clear();
    let cleaned = clean_inline_markdown(&joined);
    if !cleaned.is_empty() {
        blocks.push(HoverBlock::Paragraph(cleaned));
    }
}

fn parse_opening_fence(trimmed: &str) -> Option<(char, usize, String)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let rest = trimmed[count..].trim();
    // An inline triple-backtick span like ```code``` on one line is not a block fence.
    if first == '`' && rest.contains('`') {
        return None;
    }
    let lang = rest
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    Some((first, count, lang))
}

fn is_closing_fence(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() < 3 {
        return false;
    }
    compact.chars().all(|c| c == '-')
        || compact.chars().all(|c| c == '*')
        || compact.chars().all(|c| c == '_')
}

fn parse_atx_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim();
    if text.is_empty() { None } else { Some(text) }
}

fn parse_standalone_bold_label(trimmed: &str) -> Option<&str> {
    let inner = trimmed.strip_prefix("**")?.strip_suffix("**")?;
    if inner.is_empty() || inner.len() > 64 || inner.contains("**") {
        return None;
    }
    Some(inner.trim())
}

fn is_example_heading(heading: &str) -> bool {
    let lower = heading.to_ascii_lowercase();
    lower == "example" || lower == "examples" || lower.starts_with("example ")
}

fn is_typst_fence_lang(lang: &str) -> bool {
    matches!(
        lang.to_ascii_lowercase().as_str(),
        "typst" | "typc" | "typm" | "typ"
    )
}

fn is_inline_data_image_line(trimmed: &str) -> bool {
    if trimmed.starts_with("![") && trimmed.contains("](data:image/") {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("<img") && lower.contains("data:image/")
}

fn strip_inline_data_images(line: &str) -> String {
    let mut out = line.to_owned();
    while let Some(start) = out.find("![") {
        let after_start = &out[start + 2..];
        let Some(mid) = after_start.find("](data:image/") else {
            break;
        };
        let uri_start = start + 2 + mid + 2;
        if let Some(close_rel) = out[uri_start..].find(')') {
            out.replace_range(start..=uri_start + close_rel, "");
        } else {
            break;
        }
    }
    out.trim().to_owned()
}

/// Parses a structured parameter list bullet into `(name, type, description)`.
///
/// Recognizes:
/// - `` `caption`: content `` (from `build_rich_typst_hover_markdown`)
/// - `` `caption`: `content` - Optional caption text ``
/// - `title (content): Banner heading text` (Tinymist / `tidy` doc comments)
/// - `` `title` (content): Banner heading text ``
fn parse_param_bullet(raw: &str) -> Option<(String, String, String)> {
    let trimmed = raw.trim();

    // Form 1: Backtick-quoted parameter name: `` `name`: ... `` or `` `name` (type): desc ``.
    if let Some(after_open) = trimmed.strip_prefix('`') {
        let close = after_open.find('`')?;
        let name = after_open[..close].trim();
        if !is_plausible_param_name(name) {
            return None;
        }
        let rest = after_open[close + 1..].trim();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let (ty, desc) = split_type_and_desc(after_colon.trim());
            return Some((name.to_owned(), ty, desc));
        }
        if let Some((ty, desc)) = parse_parenthesized_type_and_desc(rest) {
            return Some((name.to_owned(), ty, desc));
        }
        return None;
    }

    // Form 2: Bold parameter name: `**name** (type): desc` or `**name**: type`.
    if let Some(after_open) = trimmed.strip_prefix("**") {
        let close = after_open.find("**")?;
        let name = after_open[..close].trim().trim_matches('`');
        if !is_plausible_param_name(name) {
            return None;
        }
        let rest = after_open[close + 2..].trim();
        if let Some(after_colon) = rest.strip_prefix(':') {
            let (ty, desc) = split_type_and_desc(after_colon.trim());
            return Some((name.to_owned(), ty, desc));
        }
        if let Some((ty, desc)) = parse_parenthesized_type_and_desc(rest) {
            return Some((name.to_owned(), ty, desc));
        }
        return None;
    }

    // Form 3: Tidy doc parameter syntax: `title (content): Banner heading text`.
    let name_len = trimmed
        .as_bytes()
        .iter()
        .take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        .count();
    if name_len > 0 {
        let name = &trimmed[..name_len];
        let rest = trimmed[name_len..].trim_start();
        if is_plausible_param_name(name)
            && let Some((ty, desc)) = parse_parenthesized_type_and_desc(rest)
        {
            return Some((name.to_owned(), ty, desc));
        }
    }

    None
}

fn is_plausible_param_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 40 {
        return false;
    }
    let core = name.strip_prefix("..").unwrap_or(name);
    !core.is_empty()
        && core
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn parse_parenthesized_type_and_desc(rest: &str) -> Option<(String, String)> {
    let inner_start = rest.strip_prefix('(')?;
    let close = inner_start.find(')')?;
    let ty = clean_inline_markdown(&inner_start[..close]);
    let after = inner_start[close + 1..].trim();
    let desc_raw = after
        .strip_prefix(':')
        .or_else(|| after.strip_prefix("--"))
        .or_else(|| after.strip_prefix('-'))
        .unwrap_or(after);
    let desc = clean_inline_markdown(desc_raw.trim());
    Some((ty, desc))
}

fn split_type_and_desc(rest: &str) -> (String, String) {
    if let Some((ty_raw, desc_raw)) = rest.split_once(" -- ") {
        return (
            clean_inline_markdown(ty_raw.trim()),
            clean_inline_markdown(desc_raw.trim()),
        );
    }
    if let Some((ty_raw, desc_raw)) = rest.split_once(" - ") {
        return (
            clean_inline_markdown(ty_raw.trim()),
            clean_inline_markdown(desc_raw.trim()),
        );
    }
    (clean_inline_markdown(rest), String::new())
}

/// Strips raw Markdown formatting tokens (`**bold**`, `` `code` ``, `[label](url)`, `*em*`)
/// into clean readable prose while leaving normal identifiers and math operators intact.
fn clean_inline_markdown(input: &str) -> String {
    let linked = strip_markdown_links(input);
    let mut out = String::with_capacity(linked.len());
    let chars: Vec<char> = linked.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        // Strip `**` bold delimiters.
        if chars[i] == '*' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            continue;
        }
        // Strip inline backticks cleanly.
        if chars[i] == '`' {
            i += 1;
            continue;
        }
        // Strip single `*em*` emphasis delimiters when wrapping non-space text.
        if chars[i] == '*' {
            let prev_space = i == 0 || chars[i - 1].is_whitespace() || chars[i - 1] == '(';
            let next_non_space = chars.get(i + 1).is_some_and(|c| !c.is_whitespace());
            if prev_space
                && next_non_space
                && let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '*')
            {
                let end_idx = i + 1 + rel_end;
                if end_idx > i + 1 && !chars[end_idx - 1].is_whitespace() {
                    for &ch in &chars[i + 1..end_idx] {
                        if ch != '`' {
                            out.push(ch);
                        }
                    }
                    i = end_idx + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_bracket) = rest.find('[') {
        out.push_str(&rest[..open_bracket]);
        let after_open = &rest[open_bracket + 1..];
        let Some(close_bracket) = after_open.find("](") else {
            out.push('[');
            rest = after_open;
            continue;
        };
        let label = &after_open[..close_bracket];
        let after_mid = &after_open[close_bracket + 2..];
        let Some(close_paren) = after_mid.find(')') else {
            out.push('[');
            rest = after_open;
            continue;
        };
        let url = &after_mid[..close_paren];
        if label.trim().is_empty() {
            out.push_str(url.trim());
        } else {
            out.push_str(label);
        }
        rest = &after_mid[close_paren + 1..];
    }
    out.push_str(rest);
    out
}

// =============================================================================
// Interactive Hover Actions & Widget
// =============================================================================

/// Interactive actions dispatched by [`typst_hover_widget`] to the shell host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypstHoverAction {
    /// Jump editor directly to the definition of the hovered symbol.
    GoToDefinition {
        /// 0-based source line of the hovered token.
        line: u32,
        /// 0-based UTF-16 source column of the hovered token.
        col: u32,
    },
    /// Open the inline Peek Definition overlay for the hovered symbol.
    PeekDefinition {
        /// 0-based source line of the hovered token.
        line: u32,
        /// 0-based UTF-16 source column of the hovered token.
        col: u32,
    },
    /// Open the workspace Find References popover for the hovered symbol.
    FindReferences {
        /// 0-based source line of the hovered token.
        line: u32,
        /// 0-based UTF-16 source column of the hovered token.
        col: u32,
    },
    /// Copy a signature, example snippet, color hex, or full hover docs to the clipboard.
    CopyText {
        /// Text payload to copy to the system clipboard.
        text: String,
        /// Short confirmation label (e.g. `"Copied signature"`).
        label: &'static str,
    },
    /// Insert a runnable Typst example snippet at the active editor caret.
    InsertExample(String),
    /// Surgically replace a byte range in the active buffer (used for one-click package version
    /// upgrades and clicking version pills in package hover cards).
    ReplaceRange {
        /// Inclusive UTF-8 start byte offset in the active buffer.
        start_byte: usize,
        /// Exclusive UTF-8 end byte offset in the active buffer.
        end_byte: usize,
        /// Replacement text (for example `"@preview/cetz:0.4.2"`).
        replacement: String,
        /// Short toast confirmation message (for example `"Updated @preview/cetz to 0.4.2"`).
        label: String,
    },
    /// Open an external HTTPS URL (Typst Universe package page or upstream repository),
    /// strictly honoring Air-Gapped Offline Mode in the shell host.
    OpenExternalUrl(String),
    /// Close and dismiss the hover card.
    Close,
}

/// Renders the interactive, viewport-aware, smooth-scrolling VS Code + Tinymist Typst hover card.
pub(crate) fn typst_hover_widget(
    state: Signal<TypstHoverState>,
    viewport: Signal<(f32, f32)>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    let parsed_doc =
        computed(move || state.with(|h| parse_hover_document(&h.info.markdown, &h.info.contents)));

    let card_rect = computed(move || {
        let (vw, vh) = viewport.get();
        state.with(|h| {
            let (card_w, card_h) = if h.expanded {
                (EXPANDED_CARD_WIDTH, EXPANDED_CARD_MAX_HEIGHT)
            } else {
                (COMPACT_CARD_WIDTH, COMPACT_CARD_MAX_HEIGHT)
            };
            let (left, top, placed_above) =
                compute_hover_card_rect(h.x, h.y, h.anchor_line_height, card_w, card_h, vw, vh);
            (left, top, card_w, card_h, placed_above)
        })
    });

    // Outer pointer-bridge wrapper (`6px` padding around the visible card) prevents diagonal
    // cursor movement across the small token gap from triggering a spurious mouse-leave dismiss.
    view()
        .absolute()
        .left(move || px((card_rect.get().0 - POINTER_BRIDGE_PAD_PX).max(0.0)))
        .top(move || px((card_rect.get().1 - POINTER_BRIDGE_PAD_PX).max(0.0)))
        .p(px(POINTER_BRIDGE_PAD_PX))
        .on_mouse_enter(move |_: &MouseEvent| {
            state.update(|h| {
                h.pointer_inside = true;
                h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
            });
        })
        .on_mouse_leave(move |_: &MouseEvent| {
            state.update(|h| {
                h.pointer_inside = false;
            });
            schedule_hover_dismiss(state, HOVER_DISMISS_DELAY_MS);
        })
        .child(
            view()
                .test_id("typst-hover-periscope-card")
                .w(move || px(card_rect.get().2))
                .max_h(move || px(card_rect.get().3))
                .flex_col()
                .rounded(px(10.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || {
                    if state.with(|h| h.pinned) {
                        theme().primary.opacity(0.65)
                    } else {
                        theme().border
                    }
                })
                .shadow_lg()
                .overflow_hidden()
                // 1. Header Bar
                .child(hover_header_bar(state, on_action))
                // 2. Smooth Scrollable Documentation Body
                //    Note: omit `.flex_1().min_h(0)` inside an auto-height `max_h` parent so Taffy
                //    gives the scroll container its natural content height clamped cleanly to `max_h`.
                .child(
                    scroll()
                        .smooth_wheel(true)
                        .test_id("typst-hover-scroll")
                        .w_full()
                        .max_h(move || px((card_rect.get().3 - CARD_CHROME_VERTICAL_PX).max(160.0)))
                        .child(
                            view()
                                .flex_col()
                                .w_full()
                                .p_3()
                                .gap_2()
                                // Dedicated VS Code Tinymist Package Hover View (`@preview/...` / `@local/...`)
                                .child(when(
                                    move || state.with(|h| h.package_info.is_some()),
                                    move || package_hover_body(state, on_action),
                                ))
                                // Live Evaluated Value banner
                                .child(when(
                                    move || {
                                        state.with(|h| h.package_info.is_none())
                                            && parsed_doc.with(|d| d.evaluated_value.is_some())
                                    },
                                    move || evaluated_value_banner(parsed_doc, on_action),
                                ))
                                // Framed Signature block with inline Copy button
                                .child(when(
                                    move || {
                                        state.with(|h| h.package_info.is_none())
                                            && parsed_doc.with(|d| d.signature.is_some())
                                    },
                                    move || signature_card(parsed_doc, on_action),
                                ))
                                // Tinymist Periscope live rendered SVG preview frame
                                .child(when(
                                    move || {
                                        state.with(|h| {
                                            h.package_info.is_none()
                                                && h.info
                                                    .periscope_svg_uri
                                                    .as_deref()
                                                    .is_some_and(|u| !u.trim().is_empty())
                                        })
                                    },
                                    move || periscope_svg_frame(state),
                                ))
                                // Optional inline Color Swatch preview bar
                                .child(when(
                                    move || {
                                        state.with(|h| {
                                            h.package_info.is_none() && h.color_swatch.is_some()
                                        })
                                    },
                                    move || color_swatch_bar(state, on_action),
                                ))
                                // Structured Markdown blocks & interactive example cards
                                .child(when(
                                    move || state.with(|h| h.package_info.is_none()),
                                    move || {
                                        view().w_full().flex_col().gap_2().child(each(
                                            move || parsed_doc.with(indexed_hover_blocks),
                                            |(idx, ex_idx, block)| {
                                                (*idx, *ex_idx, block_render_key(block))
                                            },
                                            move |row_sig, _pos| {
                                                let (_, ex_idx, block) = row_sig.get_untracked();
                                                render_hover_block(block, ex_idx, on_action)
                                            },
                                        ))
                                    },
                                )),
                        ),
                )
                // 3. VS Code Action Footer Bar
                .child(hover_action_footer(state, on_action)),
        )
}

fn hover_header_bar(
    state: Signal<TypstHoverState>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    let is_pinned = move || state.with(|h| h.pinned);
    let is_expanded = move || state.with(|h| h.expanded);

    view()
        .px(px(10.0))
        .py(px(6.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink(0.0)
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        .child(icon_view_tinted(Icon::BookOpen, 13.0, move || {
            theme().primary
        }))
        .child(pill_badge(move || {
            state.with(|h| normalized_symbol_kind(&h.symbol_kind))
        }))
        .child(
            view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                text(move || {
                    state.with(|h| {
                        let name = h.symbol_name.trim();
                        if !name.is_empty() {
                            name.to_owned()
                        } else if h
                            .info
                            .periscope_svg_uri
                            .as_deref()
                            .is_some_and(|u| !u.trim().is_empty())
                        {
                            "Tinymist Periscope Hover".to_owned()
                        } else {
                            "Tinymist Hover".to_owned()
                        }
                    })
                })
                .text_xs()
                .font_family(DEFAULT_CODE_FONT_STACK)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().popover_foreground),
            ),
        )
        // Pin toggle button (keeps hover card open while editing/scrolling)
        .child(
            button()
                .test_id("hover-pin-btn")
                .accessibility_label("Pin hover card")
                .tooltip(bar_tooltip("Pin hover (keep open while editing)"))
                .selected(is_pinned)
                .cursor(Cursor::Pointer)
                .on_press(move || {
                    state.update(|h| {
                        h.pinned = !h.pinned;
                        h.dismiss_seq = h.dismiss_seq.wrapping_add(1);
                    });
                })
                .w(px(22.0))
                .h(px(20.0))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(move || {
                    if is_pinned() {
                        theme().primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .bg(move || {
                    if is_pinned() {
                        theme().primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_pinned() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().accent
                        }
                    })
                })
                .active(|s| s.opacity(0.82))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_tinted(Icon::Pin, 11.5, move || {
                    if is_pinned() {
                        theme().primary_foreground
                    } else {
                        theme().muted_foreground
                    }
                })),
        )
        // Expand / Compact toggle button
        .child(
            button()
                .test_id("hover-expand-btn")
                .accessibility_label("Toggle expanded hover size")
                .tooltip(bar_tooltip("Toggle compact / expanded hover size"))
                .selected(is_expanded)
                .cursor(Cursor::Pointer)
                .on_press(move || {
                    state.update(|h| {
                        h.expanded = !h.expanded;
                    });
                })
                .w(px(22.0))
                .h(px(20.0))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(move || {
                    if is_expanded() {
                        theme().primary.opacity(0.6)
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .bg(move || {
                    if is_expanded() {
                        theme().accent
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.82))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_tinted(Icon::Maximize, 11.0, move || {
                    if is_expanded() {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    }
                })),
        )
        // Close X button
        .child(close_x_button(
            "Dismiss Hover Card",
            20.0,
            11.0,
            4.0,
            move || {
                state.update(|h| {
                    h.open = false;
                    h.pinned = false;
                    h.pointer_inside = false;
                });
                on_action(TypstHoverAction::Close);
            },
        ))
}

fn evaluated_value_banner(
    parsed_doc: Memo<ParsedHoverDoc>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .px(px(9.0))
        .py(px(6.0))
        .rounded(px(7.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().primary.opacity(0.10))
        .border_1()
        .border_color(move || theme().primary.opacity(0.32))
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            view()
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .flex_shrink(0.0)
                .bg(move || theme().primary.opacity(0.18))
                .child(
                    text("EVAL")
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().primary),
                ),
        )
        .child(
            view().flex_1().min_w(px(0.0)).child(
                text(move || parsed_doc.with(|d| d.evaluated_value.clone().unwrap_or_default()))
                    .text_xs()
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().popover_foreground),
            ),
        )
        .child(inline_chip_button(
            None,
            "Copy",
            "Copy evaluated value",
            false,
            move || {
                let val = parsed_doc.with_untracked(|d| d.evaluated_value.clone());
                if let Some(text) = val {
                    on_action(TypstHoverAction::CopyText {
                        text,
                        label: "Copied evaluated value",
                    });
                }
            },
        ))
}

fn signature_card(
    parsed_doc: Memo<ParsedHoverDoc>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .px(px(9.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            view().flex_1().min_w(px(0.0)).child(
                text(move || parsed_doc.with(|d| d.signature.clone().unwrap_or_default()))
                    .text_xs()
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().popover_foreground),
            ),
        )
        .child(inline_chip_button(
            Some("hover-copy-signature"),
            "Copy",
            "Copy Typst signature",
            false,
            move || {
                let sig = parsed_doc.with_untracked(|d| d.signature.clone());
                if let Some(text) = sig {
                    on_action(TypstHoverAction::CopyText {
                        text,
                        label: "Copied signature",
                    });
                }
            },
        ))
}

fn periscope_svg_frame(state: Signal<TypstHoverState>) -> impl IntoElement {
    view()
        .w_full()
        .p_2()
        .rounded(px(8.0))
        .border_curve(BorderCurve::Continuous)
        .bg(white())
        .border_1()
        .border_color(move || theme().border)
        .items_center()
        .justify_center()
        .child(
            image(move || state.with(|s| s.info.periscope_svg_uri.clone().unwrap_or_default()))
                .w_full()
                .h(px(140.0))
                .object_fit(ResizeMode::Contain),
        )
}

fn color_swatch_bar(
    state: Signal<TypstHoverState>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            view()
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink(0.0)
                .rounded(px(4.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || {
                    let (r, g, b, a) = state
                        .with(|s| s.color_swatch)
                        .unwrap_or((0.5, 0.5, 0.5, 1.0));
                    Rgba {
                        r: r.clamp(0.0, 1.0),
                        g: g.clamp(0.0, 1.0),
                        b: b.clamp(0.0, 1.0),
                        a: a.clamp(0.0, 1.0),
                    }
                    .to_hsla()
                }),
        )
        .child(
            text(move || {
                state
                    .with(|s| s.color_swatch)
                    .map_or_else(String::new, |(r, g, b, a)| format_rgba_hex(r, g, b, a))
            })
            .text_xs()
            .font_family(DEFAULT_CODE_FONT_STACK)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(move || theme().secondary_foreground)
            .flex_1(),
        )
        .child(inline_chip_button(
            None,
            "Copy Hex",
            "Copy color hex value",
            false,
            move || {
                if let Some((r, g, b, a)) = state.with_untracked(|s| s.color_swatch) {
                    on_action(TypstHoverAction::CopyText {
                        text: format_rgba_hex(r, g, b, a),
                        label: "Copied color hex",
                    });
                }
            },
        ))
}

fn render_hover_block(
    block: HoverBlock,
    example_index: Option<usize>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> View {
    match block {
        HoverBlock::Heading(heading) => view().w_full().pt(px(2.0)).child(
            text(heading)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().primary),
        ),
        HoverBlock::Paragraph(prose) => view().w_full().child(
            text(prose)
                .text_xs()
                .text_color(move || theme().popover_foreground),
        ),
        HoverBlock::Bullet(item) => view()
            .w_full()
            .flex_row()
            .items_start()
            .gap(px(6.0))
            .pl(px(4.0))
            .child(
                text("-")
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().primary),
            )
            .child(
                view().flex_1().min_w(px(0.0)).child(
                    text(item)
                        .text_xs()
                        .text_color(move || theme().popover_foreground),
                ),
            ),
        HoverBlock::Param { name, ty, desc } => {
            let mut row = view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .py(px(1.5))
                .child(
                    view()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            text(name)
                                .text_size(px(11.0))
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        ),
                );
            if !ty.is_empty() {
                row = row.child(
                    text(ty)
                        .text_size(px(11.0))
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || theme().primary),
                );
            }
            if !desc.is_empty() {
                row = row.child(
                    text(desc)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                );
            }
            row
        }
        HoverBlock::CodeBlock {
            lang,
            code,
            is_example,
        } => {
            let header_label = if is_example {
                let lang_tag = if lang.is_empty() {
                    "typst"
                } else {
                    lang.as_str()
                };
                format!("Example ({lang_tag})")
            } else if lang.is_empty() {
                "Snippet".to_owned()
            } else {
                lang
            };

            let code_for_copy = code.clone();
            let code_for_insert = code.clone();

            let copy_tid = example_index.map(|i| format!("hover-copy-example-{i}"));
            let insert_tid = example_index.map(|i| format!("hover-insert-example-{i}"));

            let mut header = view()
                .w_full()
                .px(px(8.0))
                .py(px(4.0))
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .bg(move || theme().muted)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(header_label)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground)
                        .flex_1(),
                )
                .child(inline_chip_button(
                    copy_tid.as_deref(),
                    "Copy",
                    "Copy code snippet",
                    false,
                    move || {
                        on_action(TypstHoverAction::CopyText {
                            text: code_for_copy.clone(),
                            label: if is_example {
                                "Copied Typst example"
                            } else {
                                "Copied code snippet"
                            },
                        });
                    },
                ));

            if is_example {
                header = header.child(inline_chip_button(
                    insert_tid.as_deref(),
                    "Insert",
                    "Insert example at editor caret",
                    true,
                    move || {
                        on_action(TypstHoverAction::InsertExample(code_for_insert.clone()));
                    },
                ));
            }

            view()
                .w_full()
                .flex_col()
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().border)
                .overflow_hidden()
                .child(header)
                .child(
                    view().w_full().px(px(8.0)).py(px(6.0)).child(
                        text(code)
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().foreground),
                    ),
                )
        }
        HoverBlock::Divider => view()
            .w_full()
            .h(px(1.0))
            .my(px(2.0))
            .bg(move || theme().border),
    }
}

fn package_hover_body(
    state: Signal<TypstHoverState>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    let pkg_memo = computed(move || state.with(|h| h.package_info.clone()));
    let amber_bg = AdaptiveColor::rgb(0xfef3c7, 0x451a03);
    let amber_border = AdaptiveColor::rgb(0xd97706, 0xb45309);
    let amber_fg = AdaptiveColor::rgb(0x92400e, 0xfde68a);
    let green_bg = AdaptiveColor::rgb(0xdcfce7, 0x052e16);
    let green_border = AdaptiveColor::rgb(0x16a34a, 0x15803d);
    let green_fg = AdaptiveColor::rgb(0x166534, 0x86efac);

    view()
        .test_id("hover-pkg-body")
        .w_full()
        .flex_col()
        .gap_2()
        // 1. Version Comparison & Upgrade Status Card (Called vs Latest + One-Click Upgrade)
        .child(
            view()
                .test_id("hover-pkg-status-card")
                .w_full()
                .p(px(9.0))
                .rounded(px(8.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .gap(px(7.0))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        // Called version pill
                        .child(
                            view()
                                .test_id("hover-pkg-called-ver")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text(move || {
                                        pkg_memo.with(|opt| match opt {
                                            Some(p) if !p.called_version.is_empty() => {
                                                format!("Called: v{}", p.called_version)
                                            }
                                            Some(_) => "Called: unspecified".to_owned(),
                                            None => String::new(),
                                        })
                                    })
                                    .text_size(px(11.0))
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        // Latest version pill (shown when package is known in registry)
                        .child(when(
                            move || {
                                pkg_memo.with(|opt| {
                                    opt.as_ref().and_then(|p| p.latest_version.as_ref()).is_some()
                                })
                            },
                            move || {
                                view()
                                    .test_id("hover-pkg-latest-ver")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(move || theme().primary.opacity(0.14))
                                    .border_1()
                                    .border_color(move || theme().primary.opacity(0.45))
                                    .child(
                                        text(move || {
                                            pkg_memo.with(|opt| {
                                                opt.as_ref()
                                                    .and_then(|p| p.latest_version.as_deref())
                                                    .map(|v| format!("Latest: v{v}"))
                                                    .unwrap_or_default()
                                            })
                                        })
                                        .text_size(px(11.0))
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary),
                                    )
                            },
                        ))
                        .child(view().flex_1())
                        // Status badge
                        .child(
                            view()
                                .test_id("hover-pkg-status-badge")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .border_1()
                                .bg(move || {
                                    pkg_memo.with(|opt| match opt.as_ref().map(|p| &p.status) {
                                        Some(PackageVersionStatus::UpToDate) => green_bg,
                                        Some(PackageVersionStatus::UpdateAvailable { .. }) => {
                                            amber_bg
                                        }
                                        Some(
                                            PackageVersionStatus::VersionNotFound { .. }
                                            | PackageVersionStatus::PackageNotFound,
                                        ) => theme().destructive.opacity(0.14),
                                        _ => theme().muted,
                                    })
                                })
                                .border_color(move || {
                                    pkg_memo.with(|opt| match opt.as_ref().map(|p| &p.status) {
                                        Some(PackageVersionStatus::UpToDate) => green_border,
                                        Some(PackageVersionStatus::UpdateAvailable { .. }) => {
                                            amber_border
                                        }
                                        Some(
                                            PackageVersionStatus::VersionNotFound { .. }
                                            | PackageVersionStatus::PackageNotFound,
                                        ) => theme().destructive.opacity(0.5),
                                        _ => theme().border,
                                    })
                                })
                                .child(
                                    text(move || {
                                        pkg_memo.with(|opt| match opt.as_ref().map(|p| &p.status) {
                                            Some(PackageVersionStatus::UpToDate) => {
                                                "Up to date".to_owned()
                                            }
                                            Some(PackageVersionStatus::UpdateAvailable {
                                                ..
                                            }) => "Newer version available".to_owned(),
                                            Some(PackageVersionStatus::VersionNotFound {
                                                ..
                                            }) => "Version not found".to_owned(),
                                            Some(PackageVersionStatus::VersionUnspecified {
                                                ..
                                            }) => "Select version".to_owned(),
                                            Some(PackageVersionStatus::PackageNotFound) => {
                                                "Package not found".to_owned()
                                            }
                                            None => String::new(),
                                        })
                                    })
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        pkg_memo.with(|opt| match opt.as_ref().map(|p| &p.status) {
                                            Some(PackageVersionStatus::UpToDate) => green_fg,
                                            Some(PackageVersionStatus::UpdateAvailable {
                                                ..
                                            }) => amber_fg,
                                            Some(
                                                PackageVersionStatus::VersionNotFound { .. }
                                                | PackageVersionStatus::PackageNotFound,
                                            ) => theme().destructive,
                                            _ => theme().muted_foreground,
                                        })
                                    }),
                                ),
                        ),
                )
                // One-click Upgrade / Use Latest CTA bar when called != latest
                .child(when(
                    move || {
                        pkg_memo.with(|opt| {
                            opt.as_ref().is_some_and(|p| {
                                matches!(
                                    p.status,
                                    PackageVersionStatus::UpdateAvailable { .. }
                                        | PackageVersionStatus::VersionNotFound { latest: Some(_) }
                                        | PackageVersionStatus::VersionUnspecified {
                                            latest: Some(_)
                                        }
                                )
                            })
                        })
                    },
                    move || {
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(move || {
                                    pkg_memo.with(|opt| match opt.as_ref().map(|p| &p.status) {
                                        Some(PackageVersionStatus::UpdateAvailable { latest }) => {
                                            format!("Upgrade this #import directly to v{latest}")
                                        }
                                        Some(PackageVersionStatus::VersionNotFound {
                                            latest: Some(latest),
                                        }) => {
                                            format!("Switch to the latest known release v{latest}")
                                        }
                                        Some(PackageVersionStatus::VersionUnspecified {
                                            latest: Some(latest),
                                        }) => {
                                            format!("Pin this package to latest release v{latest}")
                                        }
                                        _ => String::new(),
                                    })
                                })
                                .text_size(px(11.0))
                                .text_color(move || theme().muted_foreground)
                                .flex_1(),
                            )
                            .child(
                                button()
                                    .test_id("hover-pkg-upgrade-btn")
                                    .accessibility_label("Upgrade package version in editor")
                                    .tooltip(bar_tooltip(
                                        "Replace package version in editor with the latest release",
                                    ))
                                    .cursor(Cursor::Pointer)
                                    .on_press(move || {
                                        if let Some(pkg) = pkg_memo.get_untracked()
                                            && let Some(ref latest) = pkg.latest_version
                                        {
                                            let replacement = pkg.replacement_for_version(latest);
                                            on_action(TypstHoverAction::ReplaceRange {
                                                start_byte: pkg.replace_start_byte,
                                                end_byte: pkg.replace_end_byte,
                                                replacement,
                                                label: format!(
                                                    "Updated @{}/{} to v{latest}",
                                                    pkg.namespace, pkg.name
                                                ),
                                            });
                                        }
                                    })
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .flex_shrink(0.0)
                                    .rounded(px(6.0))
                                    .bg(move || theme().primary)
                                    .hover(|s| s.opacity(0.9))
                                    .active(|s| s.opacity(0.82))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(
                                        text(move || {
                                            pkg_memo.with(|opt| {
                                                let Some(pkg) = opt.as_ref() else {
                                                    return String::new();
                                                };
                                                let ver = pkg
                                                    .latest_version
                                                    .as_deref()
                                                    .unwrap_or_default();
                                                match pkg.status {
                                                    PackageVersionStatus::UpdateAvailable {
                                                        ..
                                                    } => format!("Upgrade to v{ver}"),
                                                    _ => format!("Use v{ver}"),
                                                }
                                            })
                                        })
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                    ),
                            )
                    },
                )),
        )
        // 2. Package Summary / Description ("What this package does")
        .child(
            view()
                .test_id("hover-pkg-description")
                .w_full()
                .flex_col()
                .gap(px(5.0))
                .child(
                    text(move || {
                        pkg_memo.with(|opt| match opt {
                            Some(p) if !p.description.trim().is_empty() => {
                                p.description.trim().to_owned()
                            }
                            Some(p) if p.status == PackageVersionStatus::PackageNotFound => {
                                format!(
                                    "Package @{}/{} was not found in the local or Typst Universe index.",
                                    p.namespace, p.name
                                )
                            }
                            Some(p) if p.namespace.eq_ignore_ascii_case("local") => {
                                "Local Typst package installed on this machine.".to_owned()
                            }
                            Some(_) => "Typst Universe package.".to_owned(),
                            None => String::new(),
                        })
                    })
                    .text_xs()
                    .text_color(move || theme().popover_foreground),
                )
                // Metadata pills: Author, License, Updated date, Categories, Cached badge
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .child(when(
                            move || {
                                pkg_memo
                                    .with(|o| o.as_ref().is_some_and(|p| !p.author.trim().is_empty()))
                            },
                            move || {
                                pill_badge(move || {
                                    pkg_memo.with(|o| {
                                        o.as_ref()
                                            .map(|p| format!("Author: {}", p.author.trim()))
                                            .unwrap_or_default()
                                    })
                                })
                            },
                        ))
                        .child(when(
                            move || {
                                pkg_memo.with(|o| {
                                    o.as_ref().is_some_and(|p| !p.license.trim().is_empty())
                                })
                            },
                            move || {
                                pill_badge(move || {
                                    pkg_memo.with(|o| {
                                        o.as_ref()
                                            .map(|p| format!("License: {}", p.license.trim()))
                                            .unwrap_or_default()
                                    })
                                })
                            },
                        ))
                        .child(when(
                            move || {
                                pkg_memo
                                    .with(|o| o.as_ref().and_then(|p| p.updated_date.as_ref()).is_some())
                            },
                            move || {
                                pill_badge(move || {
                                    pkg_memo.with(|o| {
                                        o.as_ref()
                                            .and_then(|p| p.updated_date.as_deref())
                                            .map(|d| format!("Updated: {d}"))
                                            .unwrap_or_default()
                                    })
                                })
                            },
                        ))
                        .child(when(
                            move || {
                                pkg_memo
                                    .with(|o| o.as_ref().is_some_and(|p| !p.categories.is_empty()))
                            },
                            move || {
                                pill_badge(move || {
                                    pkg_memo.with(|o| {
                                        o.as_ref()
                                            .map(|p| p.categories.join(", "))
                                            .unwrap_or_default()
                                    })
                                })
                            },
                        ))
                        .child(when(
                            move || {
                                pkg_memo.with(|o| {
                                    o.as_ref().is_some_and(|p| {
                                        p.namespace.eq_ignore_ascii_case("local")
                                            || !p.cached_versions.is_empty()
                                    })
                                })
                            },
                            move || {
                                pill_badge(move || {
                                    pkg_memo.with(|o| match o.as_ref() {
                                        Some(p) if p.namespace.eq_ignore_ascii_case("local") => {
                                            "Local package".to_owned()
                                        }
                                        Some(_) => "Cached locally".to_owned(),
                                        None => String::new(),
                                    })
                                })
                            },
                        )),
                ),
        )
        // 3. Available Versions (click to replace right in the document)
        .child(when(
            move || {
                pkg_memo.with(|o| {
                    o.as_ref()
                        .is_some_and(|p| !p.available_versions.is_empty())
                })
            },
            move || {
                view()
                    .test_id("hover-pkg-versions")
                    .w_full()
                    .flex_col()
                    .gap(px(5.0))
                    .pt(px(2.0))
                    .child(
                        text(move || {
                            pkg_memo.with(|o| {
                                let count = o.as_ref().map_or(0, |p| p.available_versions.len());
                                format!("AVAILABLE VERSIONS ({count}) | CLICK TO REPLACE")
                            })
                        })
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(5.0))
                            .child(each(
                                move || {
                                    pkg_memo.with(|opt| {
                                        let Some(pkg) = opt.as_ref() else {
                                            return Vec::new();
                                        };
                                        pkg.available_versions
                                            .iter()
                                            .take(12)
                                            .enumerate()
                                            .map(|(idx, ver)| {
                                                let is_called = ver == &pkg.called_version;
                                                let is_latest = idx == 0;
                                                let is_cached = pkg.is_version_cached(ver);
                                                (
                                                    pkg.namespace.clone(),
                                                    pkg.name.clone(),
                                                    ver.clone(),
                                                    is_called,
                                                    is_latest,
                                                    is_cached,
                                                    pkg.replace_start_byte,
                                                    pkg.replace_end_byte,
                                                    pkg.replacement_for_version(ver),
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                },
                                |(ns, name, ver, is_called, is_latest, is_cached, _, _, _)| {
                                    (
                                        ns.clone(),
                                        name.clone(),
                                        ver.clone(),
                                        *is_called,
                                        *is_latest,
                                        *is_cached,
                                    )
                                },
                                move |row_sig, _pos| {
                                    let (
                                        ns,
                                        name,
                                        ver,
                                        is_called,
                                        is_latest,
                                        is_cached,
                                        start_byte,
                                        end_byte,
                                        replacement,
                                    ) = row_sig.get_untracked();
                                    let chip_label = match (is_called, is_latest) {
                                        (true, true) => format!("v{ver} (latest, called)"),
                                        (true, false) => format!("v{ver} (called)"),
                                        (false, true) => format!("v{ver} (latest)"),
                                        (false, false) => format!("v{ver}"),
                                    };
                                    let tid = format!("hover-pkg-ver-{ver}");
                                    let tip = if is_called {
                                        format!("Currently called version: @{ns}/{name}:{ver}")
                                    } else if is_cached {
                                        format!(
                                            "Switch to @{ns}/{name}:{ver} (cached locally)"
                                        )
                                    } else {
                                        format!("Switch import to @{ns}/{name}:{ver}")
                                    };
                                    let ver_for_toast = ver.clone();
                                    let ns_for_toast = ns.clone();
                                    let name_for_toast = name.clone();
                                    button()
                                        .test_id(&tid)
                                        .accessibility_label(tip.clone())
                                        .tooltip(bar_tooltip(tip))
                                        .cursor(Cursor::Pointer)
                                        .on_press(move || {
                                            if !is_called {
                                                on_action(TypstHoverAction::ReplaceRange {
                                                    start_byte,
                                                    end_byte,
                                                    replacement: replacement.clone(),
                                                    label: format!(
                                                        "Switched @{ns_for_toast}/{name_for_toast} to v{ver_for_toast}"
                                                    ),
                                                });
                                            }
                                        })
                                        .px(px(6.5))
                                        .py(px(2.5))
                                        .rounded(px(5.0))
                                        .border_1()
                                        .border_color(move || {
                                            if is_called {
                                                theme().primary
                                            } else if is_latest {
                                                theme().primary.opacity(0.45)
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_called {
                                                theme().primary.opacity(0.18)
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .active(|s| s.opacity(0.84))
                                        .child(
                                            text(chip_label)
                                                .text_size(px(10.5))
                                                .font_family(DEFAULT_CODE_FONT_STACK)
                                                .font_weight(if is_called || is_latest {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(move || {
                                                    if is_called {
                                                        theme().primary
                                                    } else {
                                                        theme().popover_foreground
                                                    }
                                                }),
                                        )
                                },
                            )),
                    )
            },
        ))
}

fn hover_action_footer(
    state: Signal<TypstHoverState>,
    on_action: impl Fn(TypstHoverAction) + Copy + 'static,
) -> impl IntoElement {
    let is_pkg = move || state.with(|h| h.package_info.is_some());

    view()
        .px(px(10.0))
        .py(px(6.0))
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .flex_shrink(0.0)
        .bg(move || theme().sidebar)
        .border_t_1()
        .border_color(move || theme().border)
        // Package-specific external links when hovering a Typst package import
        .child(when(
            move || {
                state.with(|h| {
                    h.package_info
                        .as_ref()
                        .and_then(|p| p.universe_url.as_ref())
                        .is_some()
                })
            },
            move || {
                footer_action_button(
                    "hover-pkg-universe-link",
                    "Typst Universe",
                    "Open package page on typst.app/universe",
                    move || {
                        if let Some(url) = state.with_untracked(|h| {
                            h.package_info.as_ref().and_then(|p| p.universe_url.clone())
                        }) {
                            on_action(TypstHoverAction::OpenExternalUrl(url));
                        }
                    },
                )
            },
        ))
        .child(when(
            move || {
                state.with(|h| {
                    h.package_info
                        .as_ref()
                        .and_then(|p| p.repository.as_ref())
                        .is_some()
                })
            },
            move || {
                footer_action_button(
                    "hover-pkg-repo-link",
                    "Repository",
                    "Open package source repository",
                    move || {
                        if let Some(url) = state.with_untracked(|h| {
                            h.package_info.as_ref().and_then(|p| p.repository.clone())
                        }) {
                            on_action(TypstHoverAction::OpenExternalUrl(url));
                        }
                    },
                )
            },
        ))
        .child(when(is_pkg, move || {
            footer_action_button(
                "hover-pkg-copy-import",
                "Copy #import",
                "Copy #import line using latest version",
                move || {
                    if let Some(import_stmt) = state.with_untracked(|h| {
                        h.package_info.as_ref().map(|p| {
                            let ver = p
                                .latest_version
                                .as_deref()
                                .filter(|v| !v.is_empty())
                                .unwrap_or(&p.called_version);
                            if ver.is_empty() {
                                format!("#import \"@{}/{}\": *", p.namespace, p.name)
                            } else {
                                format!("#import \"@{}/{}:{ver}\": *", p.namespace, p.name)
                            }
                        })
                    }) {
                        on_action(TypstHoverAction::CopyText {
                            text: import_stmt,
                            label: "package #import",
                        });
                    }
                },
            )
        }))
        // Standard symbol navigation actions when hovering Typst symbols / functions
        .child(when(
            move || !is_pkg(),
            move || {
                footer_action_button(
                    "hover-action-goto-def",
                    "Go to Definition",
                    "Jump to symbol definition (F12)",
                    move || {
                        let (line, col) = state.with_untracked(|h| (h.source_line, h.source_col));
                        on_action(TypstHoverAction::GoToDefinition { line, col });
                    },
                )
            },
        ))
        .child(when(
            move || !is_pkg(),
            move || {
                footer_action_button(
                    "hover-action-peek-def",
                    "Peek Definition",
                    "Peek symbol definition inline",
                    move || {
                        let (line, col) = state.with_untracked(|h| (h.source_line, h.source_col));
                        on_action(TypstHoverAction::PeekDefinition { line, col });
                    },
                )
            },
        ))
        .child(when(
            move || !is_pkg(),
            move || {
                footer_action_button(
                    "hover-action-refs",
                    "Find References",
                    "Find all symbol references",
                    move || {
                        let (line, col) = state.with_untracked(|h| (h.source_line, h.source_col));
                        on_action(TypstHoverAction::FindReferences { line, col });
                    },
                )
            },
        ))
        .child(view().flex_1())
        .child(footer_action_button(
            "hover-action-copy",
            "Copy Docs",
            "Copy full hover documentation",
            move || {
                let docs = state.with_untracked(|h| {
                    if !h.info.markdown.trim().is_empty() {
                        h.info.markdown.trim().to_owned()
                    } else {
                        h.info.contents.trim().to_owned()
                    }
                });
                if !docs.is_empty() {
                    on_action(TypstHoverAction::CopyText {
                        text: docs,
                        label: "hover docs",
                    });
                }
            },
        ))
}

fn footer_action_button(
    test_id: &'static str,
    label: &'static str,
    tooltip_label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(test_id)
        .accessibility_label(label)
        .tooltip(bar_tooltip(tooltip_label))
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary),
        )
}

fn inline_chip_button(
    test_id: Option<&str>,
    label: &'static str,
    tooltip_label: &'static str,
    accent: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = button()
        .accessibility_label(tooltip_label)
        .tooltip(bar_tooltip(tooltip_label))
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .px(px(6.0))
        .py(px(2.0))
        .flex_shrink(0.0)
        .rounded(px(4.0))
        .border_1()
        .border_color(move || {
            if accent {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if accent {
                theme().primary
            } else {
                theme().secondary
            }
        })
        .hover(move |s| {
            if accent {
                s.opacity(0.9)
            } else {
                s.bg(move || theme().accent)
            }
        })
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if accent {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        );
    if let Some(id) = test_id {
        btn = btn.test_id(id);
    }
    btn
}

// =============================================================================
// Private Formatting & Indexing Helpers
// =============================================================================

fn normalized_symbol_kind(kind: &str) -> String {
    let trimmed = kind.trim();
    if trimmed.is_empty() {
        return "Typst".to_owned();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "rule" => "Rule".to_owned(),
        "function" | "fn" | "method" => "Function".to_owned(),
        "keyword" | "kw" => "Keyword".to_owned(),
        "math" => "Math".to_owned(),
        "symbol" | "constant" => "Symbol".to_owned(),
        "package" | "pkg" => "Package".to_owned(),
        "typst" => "Typst".to_owned(),
        _ => trimmed.to_owned(),
    }
}

fn indexed_hover_blocks(doc: &ParsedHoverDoc) -> Vec<(usize, Option<usize>, HoverBlock)> {
    let mut out = Vec::with_capacity(doc.blocks.len());
    let mut next_example_idx = 0usize;
    for (idx, block) in doc.blocks.iter().enumerate() {
        let ex_idx = if matches!(
            block,
            HoverBlock::CodeBlock {
                is_example: true,
                ..
            }
        ) {
            let current = next_example_idx;
            next_example_idx += 1;
            Some(current)
        } else {
            None
        };
        out.push((idx, ex_idx, block.clone()));
    }
    out
}

fn block_render_key(block: &HoverBlock) -> String {
    match block {
        HoverBlock::Heading(h) => format!("h:{h}"),
        HoverBlock::Paragraph(p) => format!("p:{p}"),
        HoverBlock::Bullet(b) => format!("b:{b}"),
        HoverBlock::Param { name, ty, desc } => format!("param:{name}:{ty}:{desc}"),
        HoverBlock::CodeBlock {
            lang,
            code,
            is_example,
        } => format!("code:{is_example}:{lang}:{code}"),
        HoverBlock::Divider => "div".to_owned(),
    }
}

fn format_rgba_hex(r: f32, g: f32, b: f32, a: f32) -> String {
    let rb = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let gb = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let bb = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let ab = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    if ab == 255 {
        format!("#{rb:02X}{gb:02X}{bb:02X}")
    } else {
        format!("#{rb:02X}{gb:02X}{bb:02X}{ab:02X}")
    }
}

// =============================================================================
// Unit Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_viewport_aware_hover_rect_below_above_and_clamped() {
        // Plenty of space below: stays below (`placed_above = false`).
        let (left, top, placed_above) =
            compute_hover_card_rect(120.0, 100.0, 20.0, 460.0, 380.0, 1280.0, 800.0);
        assert!(!placed_above);
        assert!((left - 120.0).abs() < 0.01);
        assert!((top - 124.0).abs() < 0.01);

        // Overflows bottom (`600 + 20 + 4 + 380 = 1004 > 776`) with room above -> flips above!
        let (left_up, top_up, placed_above_up) =
            compute_hover_card_rect(200.0, 600.0, 20.0, 460.0, 380.0, 1280.0, 800.0);
        assert!(placed_above_up);
        assert!((left_up - 200.0).abs() < 0.01);
        assert!((top_up - 216.0).abs() < 0.01);

        // Near right edge: clamps horizontally inside `viewport_w - card_w - 12.0`.
        let (clamped_x, _, _) =
            compute_hover_card_rect(1150.0, 120.0, 20.0, 460.0, 380.0, 1280.0, 800.0);
        assert!((clamped_x - (1280.0 - 460.0 - 12.0)).abs() < 0.01);

        // Negative or tiny anchors clamp cleanly inside top-left margin.
        let (min_x, min_y, _) =
            compute_hover_card_rect(-40.0, -10.0, 18.0, 460.0, 380.0, 1280.0, 800.0);
        assert!((min_x - 12.0).abs() < 0.01);
        assert!(min_y >= 12.0);
    }

    #[test]
    fn parses_rich_hover_markdown_with_evaluated_value_signature_params_and_examples() {
        let md = concat!(
            "**Evaluated value**\n\n",
            "```typst\n",
            "42\n",
            "```\n\n",
            "---\n\n",
            "```typst\n",
            "#figure(body, caption: content, placement: none | auto | top | bottom)\n",
            "```\n\n",
            "Wraps an **image**, `table`, or code block with a numbered caption.\n\n",
            "**Parameters**\n\n",
            "- `body`: positional\n",
            "- `caption`: content\n",
            "- `placement`: none | auto | top | bottom\n\n",
            "**Example**\n\n",
            "```typst\n",
            "#figure(rect(width: 4cm, height: 2cm), caption: [Sample box])\n",
            "```\n",
        );

        let parsed = parse_hover_document(md, "");
        assert_eq!(parsed.evaluated_value.as_deref(), Some("42"));
        assert_eq!(
            parsed.signature.as_deref(),
            Some("#figure(body, caption: content, placement: none | auto | top | bottom)")
        );
        assert_eq!(
            parsed.examples,
            vec!["#figure(rect(width: 4cm, height: 2cm), caption: [Sample box])".to_owned()]
        );

        assert!(parsed.blocks.iter().any(|b| matches!(
            b,
            HoverBlock::Paragraph(p)
                if p == "Wraps an image, table, or code block with a numbered caption."
        )));
        assert!(parsed.blocks.iter().any(|b| matches!(
            b,
            HoverBlock::Param { name, ty, desc }
                if name == "caption" && ty == "content" && desc.is_empty()
        )));
        assert!(parsed.blocks.iter().any(|b| matches!(
            b,
            HoverBlock::CodeBlock { is_example: true, code, .. }
                if code.contains("#figure(rect(")
        )));
    }

    #[test]
    fn parses_tidy_doc_comment_markdown_and_strips_periscope_inline_svg_tags() {
        let tidy_md = concat!(
            "![preview](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=)\n\n",
            "```typst\n",
            "#let callout(title: [Note], body)\n",
            "```\n\n",
            "Renders a highlighted [Typst](https://typst.app) callout box.\n\n",
            "- title (content): Banner heading text\n",
            "- body (content): Main callout content\n",
            "- Works cleanly across dark and light themes.\n",
        );

        let parsed = parse_hover_document(tidy_md, "fallback text");
        assert_eq!(
            parsed.signature.as_deref(),
            Some("#let callout(title: [Note], body)")
        );
        assert!(parsed.blocks.iter().any(|b| matches!(
            b,
            HoverBlock::Paragraph(p) if p == "Renders a highlighted Typst callout box."
        )));
        assert!(parsed.blocks.iter().any(|b| matches!(
            b,
            HoverBlock::Param { name, ty, desc }
                if name == "title" && ty == "content" && desc == "Banner heading text"
        )));
        assert!(parsed.blocks.iter().any(|b| matches!(
            b,
            HoverBlock::Bullet(b) if b == "Works cleanly across dark and light themes."
        )));
        // Ensure raw Periscope data URI never leaks into rendered blocks.
        for block in &parsed.blocks {
            assert!(!format!("{block:?}").contains("data:image/svg+xml"));
        }
    }

    #[test]
    fn falls_back_to_plain_text_and_sets_lsp_color_swatch() {
        let parsed = parse_hover_document("", "Evaluated length: 2.5cm");
        assert_eq!(
            parsed.blocks,
            vec![HoverBlock::Paragraph("Evaluated length: 2.5cm".to_owned())]
        );

        let mut st = TypstHoverState::default();
        st.set_lsp_color(Some(LspColorInfo {
            start_line: 0,
            start_col: 0,
            end_line: 0,
            end_col: 12,
            red: 1.0,
            green: 0.0,
            blue: 0.5,
            alpha: 1.0,
        }));
        assert_eq!(st.color_swatch, Some((1.0, 0.0, 0.5, 1.0)));
        assert_eq!(format_rgba_hex(1.0, 0.0, 0.5, 1.0), "#FF0080");
        assert_eq!(format_rgba_hex(0.0, 0.0, 0.0, 0.5), "#00000080");
    }
}
