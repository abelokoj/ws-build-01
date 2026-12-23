//! Automatic matching-word highlighting and rainbow bracket pair
//! colorization with active pair glow for NSH [`EditorDecoration`] overlays.
//!
//! All coordinates are 0-based `(line, utf16_col)` positions matching NSH v0.9.0's
//! [`EditorPosition`] and [`EditorRange`]. Foreground and background colors are encoded via
//! [`EditorDecoration::style`] (`StyleKey::Color` and `StyleKey::BackgroundColor`) so inline
//! styles take precedence cleanly over syntax highlighter token colors.

#![forbid(unsafe_code)]

use nsh_base::editor::{EditorDecoration, EditorPosition, EditorRange, EditorStyles};
use nsh_base::text_view::PartStyle;
use nsh_base::theme;
use nsh_core::element::{AdaptiveColor, BorderCurve, Style as InlineStyle, StyleRefinement};
use nsh_core::geometry::auto;
use nsh_core::prelude::{FontWeight, Hsla, SharedString, Styled, hsla, px};
use nsh_core::{Color, PropertyValue, StyleKey};

use crate::settings::CurrentLineStyle;

/// Upper byte bound for automatic matching-word highlighting to keep large files responsive.
const MAX_AUTO_WORD_HIGHLIGHT_BYTES: usize = 256 * 1024;

/// Upper byte bound for rainbow bracket pair scanning.
const MAX_RAINBOW_BRACKETS_BYTES: usize = 200 * 1024;

/// Maximum number of bracket decorations emitted for a single buffer.
const MAX_RAINBOW_BRACKETS: usize = 2500;

/// Minimum trimmed length (in Unicode scalar values) required for auto-word highlighting.
const MIN_WORD_QUERY_CHARS: usize = 2;

/// Maximum trimmed length (in Unicode scalar values) allowed for auto-word highlighting.
const MAX_WORD_QUERY_CHARS: usize = 64;

/// Parses a static `#RRGGBB` color string into [`Hsla`].
fn static_hex(hex: &str) -> Hsla {
    Hsla::parse_hex(hex).expect("valid static hex color")
}

/// Computed horizontal and vertical gutter metrics so framed active line numbers (`1`..`999999+`)
/// always hug their digits with equal symmetric left/right inner padding, expand/shrink smoothly
/// as digit count changes, and render on a single crisp line with zero overlap against adjacent
/// lines or editor code at every font size (`9pt..=28pt`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GutterLineNumberMetrics {
    /// Maximum digit count allocated for the current buffer (minimum `2`, matching NSH).
    pub digits: usize,
    /// Digit count of the currently active line (`1` for lines `1..=9`, `2` for `10..=99`, etc.).
    pub active_digits: usize,
    /// Full border-box width budget for `digits` (kept for metrics verification).
    pub slot_width_px: f32,
    /// Symmetric horizontal inner padding applied equally to left & right of the active badge.
    pub pad_x_px: f32,
    /// Border thickness around the active line-number badge (`1.5px`).
    pub border_px: f32,
    /// Tight single-line height inside the badge so the bordered box fits cleanly inside
    /// `font_size_pt * 1.54` without encroaching on lines `n - 1` or `n + 1`.
    pub badge_line_height_px: f32,
    /// Left padding applied to `EditorPart::Gutter` so max-digit framed badges never clip left.
    pub gutter_left_pad_px: f32,
    /// Right padding applied to `EditorPart::Gutter` so framed badges never collide with code.
    pub gutter_right_pad_px: f32,
}

/// Computes single-line gutter metrics for a buffer with `line_count` lines rendered at
/// `font_size_pt`.
#[must_use]
pub fn compute_gutter_line_number_metrics(
    line_count: usize,
    font_size_pt: f32,
) -> GutterLineNumberMetrics {
    let digits = (line_count.max(1).ilog10() as usize + 1).max(2);
    compute_gutter_line_number_metrics_for_digits(digits, digits, font_size_pt)
}

/// Computes single-line gutter metrics for an explicit buffer digit width (`digits.max(2)`),
/// active cursor line digit count (`active_digits.max(1)`), and font size.
#[must_use]
pub fn compute_gutter_line_number_metrics_for_digits(
    digits: usize,
    active_digits: usize,
    font_size_pt: f32,
) -> GutterLineNumberMetrics {
    let digits = digits.max(2);
    let active_digits = active_digits.max(1);
    let font_pt = if font_size_pt.is_finite() {
        font_size_pt.clamp(8.0, 48.0)
    } else {
        13.0
    };
    let border_px = 1.5_f32;
    // Equal left & right inset strictly narrower than one monospace digit (`~0.56em`) so
    // `ml(auto())` right-aligns shorter numbers (`active_digits < digits`) with zero shift.
    let pad_x_px = (font_pt * 0.28).clamp(3.5, 6.0).round();
    let frame_inset = pad_x_px + border_px;

    let digit_content_w = digits as f32 * font_pt * 0.70;
    let slot_width_px = (digit_content_w + 2.0 * frame_inset).ceil().max(28.0);

    // Reserve symmetric horizontal room on `EditorPart::Gutter` so the active badge's left and
    // right borders extend cleanly around the aligned digit column without clipping or crowding.
    let gutter_left_pad_px = (12.0 + frame_inset).ceil();
    let gutter_right_pad_px = (4.0 + frame_inset + 2.0).ceil();

    // Editor lines use `font_pt * 1.54`. Keep the framed badge's total height (`inner + 2*border`)
    // strictly inside the line height so it never bleeds into lines `n - 1` or `n + 1`.
    let row_h = font_pt * 1.54;
    let max_inner_h = (row_h - 2.0 * border_px - 2.0).max(font_pt);
    let badge_line_height_px = (font_pt * 1.24).clamp(font_pt, max_inner_h);

    GutterLineNumberMetrics {
        digits,
        active_digits,
        slot_width_px,
        pad_x_px,
        border_px,
        badge_line_height_px,
        gutter_left_pad_px,
        gutter_right_pad_px,
    }
}

/// Builds native NSH [`EditorStyles`] for the active (current) editor line band and framed
/// rounded-square active line-number gutter badge according to [`CurrentLineStyle`].
///
/// - **Option 1 (`AccentBand`, Default)**: Theme-adaptive soft `primary` tint band + `3px` left
///   accent bar + subtle top/bottom hairlines + theme-tinted rounded-square framed line number.
/// - **Option 2 (`WarmAmber`)**: Warm editorial amber spotlight + warm left bar + warm framed
///   rounded-square line number (separates cleanly from cool code keywords and blue selections).
/// - **Option 3 (`NeutralFramed`)**: Crisp neutral slate band + top/bottom borders (zero color cast
///   over syntax or color swatches) + tactile slate rounded-square framed line number badge.
/// - **`Off`**: Returns empty [`EditorStyles::default`].
#[must_use]
pub fn build_current_line_editor_styles(style: CurrentLineStyle, dark_mode: bool) -> EditorStyles {
    build_current_line_editor_styles_for_metrics(
        style,
        dark_mode,
        compute_gutter_line_number_metrics(100, 13.0),
    )
}

/// Builds [`EditorStyles`] sized precisely for the active buffer's digit width and editor font
/// size so 3+ digit active line numbers always fit on a single crisp line inside the framed box.
#[must_use]
pub fn build_current_line_editor_styles_for_metrics(
    style: CurrentLineStyle,
    dark_mode: bool,
    metrics: GutterLineNumberMetrics,
) -> EditorStyles {
    if matches!(style, CurrentLineStyle::AccentBand) {
        let t = theme();
        build_current_line_editor_styles_with_colors(
            style,
            dark_mode,
            t.primary,
            t.foreground,
            metrics,
        )
    } else {
        build_current_line_editor_styles_with_colors(
            style,
            dark_mode,
            AdaptiveColor::TRANSPARENT,
            AdaptiveColor::TRANSPARENT,
            metrics,
        )
    }
}

/// Pure color-parameterized builder for [`build_current_line_editor_styles_for_metrics`] so all
/// four modes and multi-digit gutter widths can be deterministically tested without a live NSH
/// runtime.
#[must_use]
fn build_current_line_editor_styles_with_colors(
    style: CurrentLineStyle,
    dark_mode: bool,
    primary: AdaptiveColor,
    foreground: AdaptiveColor,
    metrics: GutterLineNumberMetrics,
) -> EditorStyles {
    let mut out = EditorStyles::default();
    if !style.is_enabled() {
        return out;
    }

    let frame_inset = metrics.pad_x_px + metrics.border_px;

    // Reserve symmetric horizontal room on the gutter wrapper while keeping inactive line numbers
    // right-aligned on NSH's native digit column. The active badge auto-sizes (`w(auto())`) with
    // identical left/right padding so its box hugs 1, 2, 3, or 4+ digits symmetrically!
    out.gutter = Some(PartStyle(
        StyleRefinement::default()
            .pl(px(metrics.gutter_left_pad_px))
            .pr(px(metrics.gutter_right_pad_px))
            .into(),
    ));
    out.line_number = Some(PartStyle(
        StyleRefinement::default()
            .whitespace_nowrap()
            .line_height(px(metrics.badge_line_height_px))
            .text_right()
            .into(),
    ));

    let active_badge_base = |bg: AdaptiveColor, border_col: AdaptiveColor, fg: AdaptiveColor| {
        let base = StyleRefinement::default()
            .w(auto())
            .flex_shrink_0()
            .whitespace_nowrap()
            .bg(bg)
            .border(px(metrics.border_px))
            .border_color(border_col)
            .rounded(px(5.5))
            .border_curve(BorderCurve::Continuous)
            .px(px(metrics.pad_x_px))
            .py(px(0.0))
            .line_height(px(metrics.badge_line_height_px))
            .mr(px(-frame_inset))
            .text_center()
            .font_weight(FontWeight::BOLD)
            .text_color(fg);
        let positioned = if metrics.active_digits < metrics.digits {
            base.ml(auto())
        } else {
            base.ml(px(-frame_inset))
        };
        PartStyle(positioned.into())
    };

    match style {
        CurrentLineStyle::AccentBand => {
            let line_bg = primary.opacity(if dark_mode { 0.17 } else { 0.11 });
            let border_tb = primary.opacity(if dark_mode { 0.34 } else { 0.24 });
            let left_bar = primary;
            let badge_bg = primary.opacity(if dark_mode { 0.28 } else { 0.18 });
            let badge_border = primary.opacity(if dark_mode { 0.65 } else { 0.55 });

            out.active_line = Some(PartStyle(
                StyleRefinement::default()
                    .bg(line_bg)
                    .border_t_1()
                    .border_b_1()
                    .border_l(px(3.0))
                    .border_t_color(border_tb)
                    .border_b_color(border_tb)
                    .border_l_color(left_bar)
                    .into(),
            ));
            out.active_line_number = Some(active_badge_base(badge_bg, badge_border, foreground));
        }
        CurrentLineStyle::WarmAmber => {
            let (line_bg, border_tb, left_bar, badge_bg, badge_border, num_fg) = if dark_mode {
                (
                    static_hex("#3a2f18"),
                    static_hex("#6b5523"),
                    static_hex("#f59e0b"),
                    static_hex("#4f3e1d"),
                    static_hex("#b68d3b"),
                    static_hex("#fffbeb"),
                )
            } else {
                (
                    static_hex("#fff5cc"),
                    static_hex("#f2d379"),
                    static_hex("#d97706"),
                    static_hex("#f3df9b"),
                    static_hex("#b88c32"),
                    static_hex("#1c1917"),
                )
            };

            out.active_line = Some(PartStyle(
                StyleRefinement::default()
                    .bg(line_bg)
                    .border_t_1()
                    .border_b_1()
                    .border_l(px(3.0))
                    .border_t_color(border_tb)
                    .border_b_color(border_tb)
                    .border_l_color(left_bar)
                    .into(),
            ));
            out.active_line_number = Some(active_badge_base(
                badge_bg.into(),
                badge_border.into(),
                num_fg.into(),
            ));
        }
        CurrentLineStyle::NeutralFramed => {
            let (line_bg, border_tb, badge_bg, badge_border, num_fg) = if dark_mode {
                (
                    static_hex("#242b38"),
                    static_hex("#4b5870"),
                    static_hex("#353b4b"),
                    static_hex("#7a8296"),
                    static_hex("#ffffff"),
                )
            } else {
                (
                    static_hex("#eef2f7"),
                    static_hex("#b8c4d4"),
                    static_hex("#d1cfd9"),
                    static_hex("#9c9ba3"),
                    static_hex("#000000"),
                )
            };

            out.active_line = Some(PartStyle(
                StyleRefinement::default()
                    .bg(line_bg)
                    .border_t_1()
                    .border_b_1()
                    .border_t_color(border_tb)
                    .border_b_color(border_tb)
                    .into(),
            ));
            out.active_line_number = Some(active_badge_base(
                badge_bg.into(),
                badge_border.into(),
                num_fg.into(),
            ));
        }
        CurrentLineStyle::Off => {}
    }

    out
}

/// Summary of auto-highlighted word occurrences in the active buffer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WordMatchSummary {
    /// Matched identifier or trimmed single-line selection text.
    pub query: String,
    /// 1-based index of the active occurrence under the cursor (`0` if none).
    pub active_index_1based: usize,
    /// Total number of highlighted occurrences (capped by `max_matches`).
    pub total_matches: usize,
}

/// Computes [`EditorDecoration`] overlays for all occurrences of
/// either the active single-line selection or the identifier under the cursor.
///
/// - Returns empty decorations and [`WordMatchSummary::default`] when `source` exceeds
///   256 KiB, when no valid query is available, or when fewer than 2 occurrences exist
///   (preventing noisy boxes around unique identifiers).
/// - Uses whole-word boundaries when matching an identifier and exact substring matching
///   when the user explicitly selected non-identifier text.
/// - Applies `active_bg` to the occurrence containing `(cursor_line, cursor_col_u16)` and
///   `tint_bg` to all other occurrences.
#[must_use]
pub fn compute_auto_word_highlight_decorations(
    source: &str,
    cursor_line: u32,
    cursor_col_u16: u32,
    selected_text: &str,
    max_matches: usize,
    tint_bg: Hsla,
    active_bg: Hsla,
) -> (Vec<EditorDecoration>, WordMatchSummary) {
    if source.len() > MAX_AUTO_WORD_HIGHLIGHT_BYTES || max_matches < 2 || source.is_empty() {
        return (Vec::new(), WordMatchSummary::default());
    }

    let Some((query, whole_word)) =
        resolve_word_query(source, cursor_line, cursor_col_u16, selected_text)
    else {
        return (Vec::new(), WordMatchSummary::default());
    };

    let query_u16_len = u32::try_from(query.encode_utf16().count()).unwrap_or(0);
    if query_u16_len == 0 {
        return (Vec::new(), WordMatchSummary::default());
    }

    let mut matches: Vec<WordOccurrence> = Vec::new();
    for (idx, raw_line) in source.split('\n').enumerate() {
        let Ok(line_0) = u32::try_from(idx) else {
            break;
        };
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.len() < query.len() {
            continue;
        }
        collect_line_matches(
            line,
            line_0,
            query,
            query_u16_len,
            whole_word,
            max_matches,
            &mut matches,
        );
        if matches.len() >= max_matches {
            break;
        }
    }

    if matches.len() < 2 {
        return (Vec::new(), WordMatchSummary::default());
    }

    let mut active_index_1based = 0usize;
    let mut decorations = Vec::with_capacity(matches.len());

    for (idx, occ) in matches.iter().enumerate() {
        let is_active = active_index_1based == 0
            && occ.line == cursor_line
            && cursor_col_u16 >= occ.start_col_u16
            && cursor_col_u16 <= occ.end_col_u16;
        if is_active {
            active_index_1based = idx + 1;
        }

        let bg = if is_active { active_bg } else { tint_bg };
        let mut dec = EditorDecoration::default();
        dec.range = EditorRange::new(
            EditorPosition::new(occ.line, occ.start_col_u16),
            EditorPosition::new(occ.line, occ.end_col_u16),
        );
        dec.style = Some(style_with_bg(bg));
        dec.class = Some(SharedString::from("rounded-sm"));
        decorations.push(dec);
    }

    let summary = WordMatchSummary {
        query: query.to_owned(),
        active_index_1based,
        total_matches: matches.len(),
    };
    (decorations, summary)
}

/// Pre-scanned bracket index and base rainbow decorations built once per `(source, is_dark)`
/// edit so cursor movement only locates and highlights the 0..2 active enclosing brackets
/// without re-lexing strings, comments, or UTF-16 columns across the document.
#[derive(Clone, PartialEq, Default)]
pub struct RainbowBracketCache {
    tokens: Vec<BracketToken>,
    base_decorations: Vec<EditorDecoration>,
    is_dark: bool,
}

impl RainbowBracketCache {
    /// Scans `source` once and pre-builds all non-active rainbow bracket [`EditorDecoration`]s
    /// for theme mode `is_dark`.
    #[must_use]
    pub fn build(source: &str, is_dark: bool) -> Self {
        if source.len() > MAX_RAINBOW_BRACKETS_BYTES || source.is_empty() {
            return Self {
                tokens: Vec::new(),
                base_decorations: Vec::new(),
                is_dark,
            };
        }
        let tokens = scan_brackets(source);
        if tokens.is_empty() {
            return Self {
                tokens,
                base_decorations: Vec::new(),
                is_dark,
            };
        }
        let palette = rainbow_palette(is_dark);
        let unmatched_fg = unmatched_bracket_color(is_dark);
        let emit_count = tokens.len().min(MAX_RAINBOW_BRACKETS);
        let mut base_decorations = Vec::with_capacity(emit_count);
        for token in tokens.iter().take(emit_count) {
            base_decorations.push(build_bracket_decoration(
                token,
                &palette,
                unmatched_fg,
                None,
            ));
        }
        Self {
            tokens,
            base_decorations,
            is_dark,
        }
    }

    /// Returns `true` when the cached document has no scanned bracket tokens.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// Clones the pre-built base decorations and applies `active_pair_bg` only to the 0..2
    /// endpoints of the innermost matched bracket pair enclosing `(cursor_line, cursor_col_u16)`.
    #[must_use]
    pub fn decorations_for_cursor(
        &self,
        cursor_line: u32,
        cursor_col_u16: u32,
        active_pair_bg: Hsla,
    ) -> Vec<EditorDecoration> {
        if self.tokens.is_empty() {
            return Vec::new();
        }
        let mut decorations = self.base_decorations.clone();
        if let Some((open_idx, close_idx)) =
            find_active_bracket_pair(&self.tokens, cursor_line, cursor_col_u16)
        {
            let palette = rainbow_palette(self.is_dark);
            let unmatched_fg = unmatched_bracket_color(self.is_dark);
            let emit_count = decorations.len();
            for idx in [open_idx, close_idx] {
                if let Some(token) = self.tokens.get(idx) {
                    let glowing = build_bracket_decoration(
                        token,
                        &palette,
                        unmatched_fg,
                        Some(active_pair_bg),
                    );
                    if idx < emit_count {
                        decorations[idx] = glowing;
                    } else {
                        decorations.push(glowing);
                    }
                }
            }
        }
        decorations
    }
}

/// Computes rainbow bracket pair colorization decorations across `()`, `[]`,
/// and `{}` in a single pass, plus a background glow on the active enclosing or touching pair.
///
/// - Skips `"..."` strings, `'...'` char/string literals (preserving Rust lifetimes such as
///   `'a`, `'static`, and `'_`), `//` line comments, and `/* ... */` block comments.
/// - Cycles 6 theme-tuned foreground hues by `depth % 6` with separate palettes for dark and
///   light appearances, coloring unmatched brackets in a subtle destructive red.
/// - Highlights both endpoints of the innermost matched pair enclosing or immediately touching
///   `(cursor_line, cursor_col_u16)` with `active_pair_bg`.
/// - Guards files over 200 KiB and caps emitted bracket decorations cleanly at 2,500 entries.
#[must_use]
pub fn compute_rainbow_bracket_decorations(
    source: &str,
    cursor_line: u32,
    cursor_col_u16: u32,
    is_dark: bool,
    active_pair_bg: Hsla,
) -> Vec<EditorDecoration> {
    RainbowBracketCache::build(source, is_dark).decorations_for_cursor(
        cursor_line,
        cursor_col_u16,
        active_pair_bg,
    )
}

/// Single matched word occurrence in 0-based `(line, utf16_col)` coordinates.
#[derive(Clone, Copy)]
struct WordOccurrence {
    line: u32,
    start_col_u16: u32,
    end_col_u16: u32,
}

/// Returns `true` for identifier word characters (`alphanumeric` or `'_'`).
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Resolves the target query string and whether whole-word boundary matching applies.
fn resolve_word_query<'a>(
    source: &'a str,
    cursor_line: u32,
    cursor_col_u16: u32,
    selected_text: &'a str,
) -> Option<(&'a str, bool)> {
    if !selected_text.is_empty() {
        if selected_text.contains('\n') || selected_text.contains('\r') {
            return None;
        }
        let trimmed = selected_text.trim();
        let char_len = trimmed.chars().count();
        if !(MIN_WORD_QUERY_CHARS..=MAX_WORD_QUERY_CHARS).contains(&char_len)
            || !trimmed.chars().any(char::is_alphanumeric)
        {
            return None;
        }
        let whole_word = trimmed.chars().all(is_ident_char);
        return Some((trimmed, whole_word));
    }

    let word = extract_identifier_at_cursor(source, cursor_line, cursor_col_u16)?;
    let char_len = word.chars().count();
    if !(MIN_WORD_QUERY_CHARS..=MAX_WORD_QUERY_CHARS).contains(&char_len) {
        return None;
    }
    Some((word, true))
}

/// Extracts the identifier word containing or immediately preceding `(cursor_line, cursor_col_u16)`.
fn extract_identifier_at_cursor(
    source: &str,
    cursor_line: u32,
    cursor_col_u16: u32,
) -> Option<&str> {
    let target_idx = usize::try_from(cursor_line).ok()?;
    let raw_line = source.split('\n').nth(target_idx)?;
    let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
    let cursor_byte = utf16_col_to_byte(line, cursor_col_u16);

    let anchor_byte = if line[cursor_byte..]
        .chars()
        .next()
        .is_some_and(is_ident_char)
    {
        cursor_byte
    } else if let Some(prev_ch) = line[..cursor_byte].chars().next_back()
        && is_ident_char(prev_ch)
    {
        cursor_byte.saturating_sub(prev_ch.len_utf8())
    } else {
        return None;
    };

    let mut start = anchor_byte;
    while let Some(prev_ch) = line[..start].chars().next_back() {
        if !is_ident_char(prev_ch) {
            break;
        }
        start = start.saturating_sub(prev_ch.len_utf8());
    }

    let mut end = anchor_byte;
    while let Some(next_ch) = line[end..].chars().next() {
        if !is_ident_char(next_ch) {
            break;
        }
        end += next_ch.len_utf8();
    }

    let word = &line[start..end];
    (!word.is_empty()).then_some(word)
}

/// Converts a 0-based UTF-16 column offset to a valid UTF-8 byte offset in `line`.
fn utf16_col_to_byte(line: &str, target_col_u16: u32) -> usize {
    let mut u16_acc = 0u32;
    for (byte_idx, ch) in line.char_indices() {
        if u16_acc >= target_col_u16 {
            return byte_idx;
        }
        u16_acc = u16_acc.saturating_add(u32::try_from(ch.len_utf16()).unwrap_or(1));
    }
    line.len()
}

/// Appends all matching occurrences of `query` in `line` up to `max_matches`.
fn collect_line_matches(
    line: &str,
    line_0: u32,
    query: &str,
    query_u16_len: u32,
    whole_word: bool,
    max_matches: usize,
    out: &mut Vec<WordOccurrence>,
) {
    let mut search_from = 0usize;
    let mut last_byte = 0usize;
    let mut last_u16 = 0u32;

    while search_from < line.len() && out.len() < max_matches {
        let Some(rel) = line[search_from..].find(query) else {
            break;
        };
        let match_start = search_from + rel;
        let match_end = match_start + query.len();

        let boundary_ok = if whole_word {
            let prev_ok = line[..match_start]
                .chars()
                .next_back()
                .is_none_or(|c| !is_ident_char(c));
            let next_ok = line[match_end..]
                .chars()
                .next()
                .is_none_or(|c| !is_ident_char(c));
            prev_ok && next_ok
        } else {
            true
        };

        if boundary_ok {
            let delta_u16 =
                u32::try_from(line[last_byte..match_start].encode_utf16().count()).unwrap_or(0);
            let start_col_u16 = last_u16.saturating_add(delta_u16);
            last_byte = match_start;
            last_u16 = start_col_u16;

            out.push(WordOccurrence {
                line: line_0,
                start_col_u16,
                end_col_u16: start_col_u16.saturating_add(query_u16_len),
            });
            search_from = match_end;
        } else {
            let step = line[match_start..].chars().next().map_or(1, char::len_utf8);
            search_from = match_start + step;
        }
    }
}

/// Builds an NSH inline style setting `BackgroundColor` from an [`Hsla`] value.
fn style_with_bg(bg: Hsla) -> InlineStyle {
    InlineStyle::default().with(
        StyleKey::BackgroundColor,
        PropertyValue::Color(Some(Color::from(bg))),
    )
}

/// Builds an NSH inline style setting foreground `Color` and optional `BackgroundColor`.
fn style_with_fg_and_bg(fg: Hsla, bg: Option<Hsla>) -> InlineStyle {
    let style =
        InlineStyle::default().with(StyleKey::Color, PropertyValue::Color(Some(Color::from(fg))));
    match bg {
        Some(bg_color) => style.with(
            StyleKey::BackgroundColor,
            PropertyValue::Color(Some(Color::from(bg_color))),
        ),
        None => style,
    }
}

/// Six-color harmonious rainbow bracket palette tuned for dark or light editor surfaces.
fn rainbow_palette(is_dark: bool) -> [Hsla; 6] {
    if is_dark {
        [
            hsla(43.0 / 360.0, 0.88, 0.68, 1.0),  // Gold
            hsla(286.0 / 360.0, 0.78, 0.73, 1.0), // Orchid
            hsla(204.0 / 360.0, 0.90, 0.68, 1.0), // Sky
            hsla(156.0 / 360.0, 0.68, 0.64, 1.0), // Emerald
            hsla(20.0 / 360.0, 0.88, 0.70, 1.0),  // Coral
            hsla(238.0 / 360.0, 0.85, 0.76, 1.0), // Periwinkle
        ]
    } else {
        [
            hsla(36.0 / 360.0, 0.88, 0.27, 1.0),  // Warm Ochre
            hsla(284.0 / 360.0, 0.68, 0.34, 1.0), // Deep Plum
            hsla(210.0 / 360.0, 0.85, 0.31, 1.0), // Cobalt
            hsla(158.0 / 360.0, 0.70, 0.26, 1.0), // Forest Emerald
            hsla(16.0 / 360.0, 0.82, 0.32, 1.0),  // Burnt Terracotta
            hsla(244.0 / 360.0, 0.68, 0.34, 1.0), // Royal Indigo
        ]
    }
}

/// Destructive red foreground color for unmatched opening or closing brackets.
fn unmatched_bracket_color(is_dark: bool) -> Hsla {
    if is_dark {
        hsla(354.0 / 360.0, 0.86, 0.66, 1.0)
    } else {
        hsla(354.0 / 360.0, 0.82, 0.34, 1.0)
    }
}

/// Scanned bracket occurrence in 0-based `(line, utf16_col)` coordinates.
#[derive(Clone, PartialEq, Eq)]
struct BracketToken {
    line: u32,
    col_u16: u32,
    depth: usize,
    is_open: bool,
    matched: bool,
    pair_index: Option<usize>,
}

/// Builds a single bracket [`EditorDecoration`].
fn build_bracket_decoration(
    token: &BracketToken,
    palette: &[Hsla; 6],
    unmatched_fg: Hsla,
    active_bg: Option<Hsla>,
) -> EditorDecoration {
    let fg = if token.matched {
        palette[token.depth % palette.len()]
    } else {
        unmatched_fg
    };
    let mut dec = EditorDecoration::default();
    dec.range = EditorRange::new(
        EditorPosition::new(token.line, token.col_u16),
        EditorPosition::new(token.line, token.col_u16.saturating_add(1)),
    );
    dec.style = Some(style_with_fg_and_bg(fg, active_bg));
    if active_bg.is_some() {
        dec.class = Some(SharedString::from("rounded-sm"));
    }
    dec
}

/// Cursor-tracked UTF-8 / UTF-16 scanner over source text.
struct SourceScanner<'a> {
    source: &'a str,
    pos: usize,
    line: u32,
    col_u16: u32,
}

impl<'a> SourceScanner<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            line: 0,
            col_u16: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn peek_second(&self) -> Option<char> {
        let mut chars = self.source[self.pos..].chars();
        chars.next()?;
        chars.next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line = self.line.saturating_add(1);
            self.col_u16 = 0;
        } else if ch != '\r' {
            self.col_u16 = self
                .col_u16
                .saturating_add(u32::try_from(ch.len_utf16()).unwrap_or(1));
        }
        Some(ch)
    }

    fn advance_to(&mut self, target_byte: usize) {
        while self.pos < target_byte {
            if self.bump().is_none() {
                break;
            }
        }
    }
}

/// Single-pass bracket scanner skipping strings, comments, and Rust lifetimes.
fn scan_brackets(source: &str) -> Vec<BracketToken> {
    let mut tokens: Vec<BracketToken> = Vec::new();
    let mut open_stack: Vec<(char, usize)> = Vec::new();
    let mut scanner = SourceScanner::new(source);

    while let Some(ch) = scanner.peek() {
        match ch {
            '/' if scanner.peek_second() == Some('/') => {
                while let Some(c) = scanner.bump() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '/' if scanner.peek_second() == Some('*') => {
                scanner.bump();
                scanner.bump();
                while let Some(c) = scanner.bump() {
                    if c == '*' && scanner.peek() == Some('/') {
                        scanner.bump();
                        break;
                    }
                }
            }
            '"' => {
                scanner.bump();
                while let Some(c) = scanner.bump() {
                    if c == '\\' {
                        scanner.bump();
                    } else if c == '"' {
                        break;
                    }
                }
            }
            '\'' => {
                if let Some(end_byte) = match_single_quote_in_source(source, scanner.pos) {
                    scanner.advance_to(end_byte);
                } else {
                    scanner.bump();
                }
            }
            '(' | '[' | '{' => {
                let depth = open_stack.len();
                let idx = tokens.len();
                tokens.push(BracketToken {
                    line: scanner.line,
                    col_u16: scanner.col_u16,
                    depth,
                    is_open: true,
                    matched: false,
                    pair_index: None,
                });
                open_stack.push((ch, idx));
                scanner.bump();
            }
            ')' | ']' | '}' => {
                let expected_open = matching_opener(ch);
                let line = scanner.line;
                let col_u16 = scanner.col_u16;
                scanner.bump();

                if let Some(stack_pos) = open_stack
                    .iter()
                    .rposition(|&(open_ch, _)| open_ch == expected_open)
                {
                    // Any unclosed inner brackets remain `matched: false` (destructive red).
                    open_stack.truncate(stack_pos + 1);
                    if let Some((_, open_idx)) = open_stack.pop() {
                        let depth = open_stack.len();
                        let close_idx = tokens.len();
                        if let Some(open_tok) = tokens.get_mut(open_idx) {
                            open_tok.matched = true;
                            open_tok.pair_index = Some(close_idx);
                        }
                        tokens.push(BracketToken {
                            line,
                            col_u16,
                            depth,
                            is_open: false,
                            matched: true,
                            pair_index: Some(open_idx),
                        });
                    }
                } else {
                    tokens.push(BracketToken {
                        line,
                        col_u16,
                        depth: 0,
                        is_open: false,
                        matched: false,
                        pair_index: None,
                    });
                }
            }
            _ => {
                scanner.bump();
            }
        }
    }

    tokens
}

/// Returns the opening bracket corresponding to closing bracket `close`.
fn matching_opener(close: char) -> char {
    match close {
        ')' => '(',
        ']' => '[',
        _ => '{',
    }
}

/// Locates the innermost matched bracket pair enclosing or immediately touching
/// `(cursor_line, cursor_col_u16)`.
fn find_active_bracket_pair(
    tokens: &[BracketToken],
    cursor_line: u32,
    cursor_col_u16: u32,
) -> Option<(usize, usize)> {
    let cursor = (cursor_line, cursor_col_u16);
    let mut best: Option<(usize, usize, usize, (u32, u32))> = None;

    for (open_idx, open_tok) in tokens.iter().enumerate() {
        let open_pos = (open_tok.line, open_tok.col_u16);
        // Tokens are emitted in strictly ascending `(line, col_u16)` source order, so once an
        // opening bracket starts past the cursor no remaining opener can enclose it.
        if open_pos > cursor {
            break;
        }
        if !open_tok.is_open || !open_tok.matched {
            continue;
        }
        let Some(close_idx) = open_tok.pair_index else {
            continue;
        };
        let Some(close_tok) = tokens.get(close_idx) else {
            continue;
        };
        let close_end_pos = (close_tok.line, close_tok.col_u16.saturating_add(1));

        if cursor <= close_end_pos {
            let replace = match best {
                None => true,
                Some((_, _, best_depth, best_open_pos)) => {
                    open_tok.depth > best_depth
                        || (open_tok.depth == best_depth && open_pos >= best_open_pos)
                }
            };
            if replace {
                best = Some((open_idx, close_idx, open_tok.depth, open_pos));
            }
        }
    }

    best.map(|(open_idx, close_idx, _, _)| (open_idx, close_idx))
}

/// If `source[quote_byte]` begins a single-quoted char/string literal (and NOT a Rust
/// lifetime like `'a` / `'static` / `'_` or an English apostrophe), returns the byte index
/// immediately past its closing quote.
fn match_single_quote_in_source(source: &str, quote_byte: usize) -> Option<usize> {
    let line_start = source[..quote_byte].rfind('\n').map_or(0, |idx| idx + 1);
    let line_end = source[quote_byte..]
        .find('\n')
        .map_or(source.len(), |rel| quote_byte + rel);
    let line = &source[line_start..line_end];
    let local_idx = quote_byte - line_start;

    let prev = line[..local_idx].chars().next_back();
    if prev.is_some_and(|c| c.is_alphanumeric() || c == '&' || c == '<') {
        return None;
    }

    let after = &line[local_idx + 1..];
    let mut chars = after.char_indices();
    let (_, first) = chars.next()?;
    if first == '\r' || first == '\n' {
        return None;
    }

    // Escaped char literal (`'\n'`, `'\''`, `'\u{1234}'`) or escaped single-quoted string.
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
                return Some(quote_byte + 1 + rel + 1);
            }
        }
        return None;
    }

    // Single-character literal `'c'` (including `'('`, `')'`, `'{'`, `'}'`).
    if let Some((second_rel, '\'')) = chars.next() {
        return Some(quote_byte + 1 + second_rel + 1);
    }

    // Rust lifetime or loop label (`'a,`, `'a>`, `'outer:`, `'static;`).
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

    // Single-quoted string literal on the same line, rejecting a second Rust lifetime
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
            return Some(quote_byte + 1 + rel + 1);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use nsh_core::StyleDecl;

    use super::*;

    fn extract_fg(dec: &EditorDecoration) -> Option<Color> {
        let style = dec.style.as_ref()?;
        style.decls().iter().rev().find_map(|decl| match decl {
            StyleDecl::Set(StyleKey::Color, PropertyValue::Color(c)) => *c,
            _ => None,
        })
    }

    fn extract_bg(dec: &EditorDecoration) -> Option<Color> {
        let style = dec.style.as_ref()?;
        style.decls().iter().rev().find_map(|decl| match decl {
            StyleDecl::Set(StyleKey::BackgroundColor, PropertyValue::Color(c)) => *c,
            _ => None,
        })
    }

    #[test]
    fn auto_word_highlight_matches_whole_words_and_suppresses_unique_words() {
        let src = "let count = 1;\nlet counter = 2;\nlet next = count + 3;\n";
        let tint = hsla(0.58, 0.70, 0.50, 0.18);
        let active = hsla(0.58, 0.80, 0.50, 0.34);

        // Cursor on `count` at line 0, col 5 -> matches line 0 and line 2, NOT `counter`.
        let (decs, summary) =
            compute_auto_word_highlight_decorations(src, 0, 5, "", 200, tint, active);
        assert_eq!(summary.query, "count");
        assert_eq!(summary.total_matches, 2);
        assert_eq!(summary.active_index_1based, 1);
        assert_eq!(decs.len(), 2);
        assert_eq!(decs[0].range.start, EditorPosition::new(0, 4));
        assert_eq!(decs[0].range.end, EditorPosition::new(0, 9));
        assert_eq!(extract_bg(&decs[0]), Some(Color::from(active)));
        assert_eq!(decs[1].range.start, EditorPosition::new(2, 11));
        assert_eq!(decs[1].range.end, EditorPosition::new(2, 16));
        assert_eq!(extract_bg(&decs[1]), Some(Color::from(tint)));

        // Unique word `counter` (only 1 match) must produce zero decorations.
        let (unique_decs, unique_summary) =
            compute_auto_word_highlight_decorations(src, 1, 6, "", 200, tint, active);
        assert!(unique_decs.is_empty());
        assert_eq!(unique_summary, WordMatchSummary::default());
    }

    #[test]
    fn auto_word_highlight_handles_non_ident_selection_and_utf16_columns() {
        // 🚀 occupies 2 UTF-16 code units (4 UTF-8 bytes).
        let src = "let s = \"🚀\"; a + b;\nlet t = a + b;\n";
        let tint = hsla(0.12, 0.80, 0.55, 0.20);
        let active = hsla(0.12, 0.90, 0.55, 0.40);

        let (decs, summary) =
            compute_auto_word_highlight_decorations(src, 1, 10, "a + b", 200, tint, active);
        assert_eq!(summary.query, "a + b");
        assert_eq!(summary.total_matches, 2);
        assert_eq!(summary.active_index_1based, 2);
        // Line 0: `let s = "` (9) + `🚀` (2) + `"; ` (3) = 14 UTF-16 code units.
        assert_eq!(decs[0].range.start, EditorPosition::new(0, 14));
        assert_eq!(decs[0].range.end, EditorPosition::new(0, 19));
        assert_eq!(extract_bg(&decs[0]), Some(Color::from(tint)));
        assert_eq!(decs[1].range.start, EditorPosition::new(1, 8));
        assert_eq!(decs[1].range.end, EditorPosition::new(1, 13));
        assert_eq!(extract_bg(&decs[1]), Some(Color::from(active)));

        // Identifier extraction on the same line after an emoji also uses UTF-16 columns.
        let emoji_ident_src = "let x = \"🚀\"; alpha + alpha\n";
        let (ident_decs, ident_summary) =
            compute_auto_word_highlight_decorations(emoji_ident_src, 0, 15, "", 200, tint, active);
        assert_eq!(ident_summary.query, "alpha");
        assert_eq!(ident_summary.total_matches, 2);
        assert_eq!(ident_decs[0].range.start, EditorPosition::new(0, 14));
        assert_eq!(ident_decs[0].range.end, EditorPosition::new(0, 19));
    }

    #[test]
    fn rainbow_brackets_cycle_depth_colors_and_highlight_active_pair() {
        let src = "({[x]})";
        let glow = hsla(0.55, 0.60, 0.50, 0.25);
        let palette = rainbow_palette(true);

        // Cursor inside `[x]` at col 3 -> `[` (col 2) and `]` (col 4) get `glow`.
        let decs = compute_rainbow_bracket_decorations(src, 0, 3, true, glow);
        assert_eq!(decs.len(), 6);

        // Depths: `(` 0, `{` 1, `[` 2, `]` 2, `}` 1, `)` 0.
        assert_eq!(extract_fg(&decs[0]), Some(Color::from(palette[0])));
        assert_eq!(extract_fg(&decs[1]), Some(Color::from(palette[1])));
        assert_eq!(extract_fg(&decs[2]), Some(Color::from(palette[2])));
        assert_eq!(extract_fg(&decs[3]), Some(Color::from(palette[2])));
        assert_eq!(extract_fg(&decs[4]), Some(Color::from(palette[1])));
        assert_eq!(extract_fg(&decs[5]), Some(Color::from(palette[0])));

        // Only `[` (idx 2) and `]` (idx 3) receive the active pair background glow.
        assert_eq!(extract_bg(&decs[0]), None);
        assert_eq!(extract_bg(&decs[1]), None);
        assert_eq!(extract_bg(&decs[2]), Some(Color::from(glow)));
        assert_eq!(extract_bg(&decs[3]), Some(Color::from(glow)));
        assert_eq!(extract_bg(&decs[4]), None);
        assert_eq!(extract_bg(&decs[5]), None);
    }

    #[test]
    fn rainbow_brackets_skip_strings_comments_and_rust_lifetimes() {
        let src = "\
fn pair<'a, 'b>(x: &'a str, y: &'b str) -> &'a [u8] {
    let s = \"({[ ignored in string ]})\"; // ( ignored in comment
    let c = '(';
    /* [ ignored in block comment ] */
    x.as_bytes()
}
";
        let glow = hsla(0.55, 0.60, 0.50, 0.25);
        let decs = compute_rainbow_bracket_decorations(src, 0, 20, false, glow);
        // Real brackets: `(` `)` `[` `]` `{` `(` `)` `}` = 8 brackets total.
        assert_eq!(decs.len(), 8);
        let red = Color::from(unmatched_bracket_color(false));
        assert!(decs.iter().all(|d| extract_fg(d) != Some(red)));
        // Cursor at `(0, 20)` is inside `(x: &'a str, y: &'b str)` -> first `(` and `)`.
        assert_eq!(extract_bg(&decs[0]), Some(Color::from(glow)));
        assert_eq!(extract_bg(&decs[1]), Some(Color::from(glow)));
    }

    #[test]
    fn rainbow_brackets_mark_mismatched_and_unclosed_brackets_red() {
        let src = "([)]";
        let glow = hsla(0.55, 0.60, 0.50, 0.25);
        let red = Color::from(unmatched_bracket_color(true));
        let palette = rainbow_palette(true);

        let decs = compute_rainbow_bracket_decorations(src, 0, 0, true, glow);
        assert_eq!(decs.len(), 4);
        // `(` and `)` match at depth 0; inner `[` and trailing `]` are unmatched (red).
        assert_eq!(extract_fg(&decs[0]), Some(Color::from(palette[0])));
        assert_eq!(extract_fg(&decs[1]), Some(red));
        assert_eq!(extract_fg(&decs[2]), Some(Color::from(palette[0])));
        assert_eq!(extract_fg(&decs[3]), Some(red));
    }

    #[test]
    fn current_line_editor_styles_populate_active_line_and_framed_number_for_all_options() {
        let primary: AdaptiveColor = static_hex("#2563eb").into();
        let foreground: AdaptiveColor = static_hex("#0f172a").into();
        let metrics = compute_gutter_line_number_metrics(384, 16.0);
        for dark in [false, true] {
            let off = build_current_line_editor_styles_with_colors(
                CurrentLineStyle::Off,
                dark,
                primary,
                foreground,
                metrics,
            );
            assert!(off.active_line.is_none());
            assert!(off.active_line_number.is_none());
            assert!(off.line_number.is_none());
            assert!(off.gutter.is_none());

            let opt1 = build_current_line_editor_styles_with_colors(
                CurrentLineStyle::AccentBand,
                dark,
                primary,
                foreground,
                metrics,
            );
            let opt2 = build_current_line_editor_styles_with_colors(
                CurrentLineStyle::WarmAmber,
                dark,
                primary,
                foreground,
                metrics,
            );
            let opt3 = build_current_line_editor_styles_with_colors(
                CurrentLineStyle::NeutralFramed,
                dark,
                primary,
                foreground,
                metrics,
            );
            for st in [&opt1, &opt2, &opt3] {
                assert!(st.gutter.is_some(), "gutter padding must expand for badge");
                assert!(st.line_number.is_some(), "line_number slot must be sized");
                assert!(st.active_line.is_some(), "active_line must be styled");
                assert!(
                    st.active_line_number.is_some(),
                    "active_line_number framed badge must be styled"
                );
            }
            assert_ne!(opt1.active_line, opt2.active_line);
            assert_ne!(opt2.active_line, opt3.active_line);
            assert_ne!(opt2.active_line_number, opt3.active_line_number);
        }
    }

    #[test]
    fn gutter_line_number_metrics_accommodate_multi_digit_lines_at_all_font_sizes() {
        for font_pt in [10.0_f32, 13.0, 16.0, 20.0, 24.0, 28.0] {
            let mut prev_w = 0.0_f32;
            for (lines, expected_digits) in [
                (9, 2),
                (99, 2),
                (383, 3),
                (1420, 4),
                (12_345, 5),
                (123_456, 6),
            ] {
                let m = compute_gutter_line_number_metrics(lines, font_pt);
                assert_eq!(m.digits, expected_digits);
                let interior_w = m.slot_width_px - 2.0 * m.border_px - 2.0 * m.pad_x_px;
                let bold_digit_budget = expected_digits as f32 * font_pt * 0.68;
                assert!(
                    interior_w >= bold_digit_budget,
                    "interior_w ({interior_w}) too tight for {expected_digits} digits at {font_pt}pt (need >= {bold_digit_budget})"
                );
                let badge_total_h = m.badge_line_height_px + 2.0 * m.border_px;
                let row_h = font_pt * 1.54;
                assert!(
                    badge_total_h <= row_h + 0.01,
                    "badge height ({badge_total_h}) exceeds editor row height ({row_h}) at {font_pt}pt"
                );
                assert!(
                    m.slot_width_px >= prev_w,
                    "slot width must grow monotonically across digit counts"
                );
                prev_w = m.slot_width_px;
            }
        }
    }

    fn hsla_relative_luminance(c: Hsla) -> f64 {
        let h = f64::from(c.h) * 360.0;
        let s = f64::from(c.s);
        let l = f64::from(c.l);
        let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = chroma * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = l - chroma / 2.0;
        let (r, g, b) = if h < 60.0 {
            (chroma, x, 0.0)
        } else if h < 120.0 {
            (x, chroma, 0.0)
        } else if h < 180.0 {
            (0.0, chroma, x)
        } else if h < 240.0 {
            (0.0, x, chroma)
        } else if h < 300.0 {
            (x, 0.0, chroma)
        } else {
            (chroma, 0.0, x)
        };
        let to_lin = |v: f64| {
            let v = (v + m).clamp(0.0, 1.0);
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * to_lin(r) + 0.7152 * to_lin(g) + 0.0722 * to_lin(b)
    }

    fn contrast_between(fg: Hsla, bg: Hsla) -> f64 {
        let lf = hsla_relative_luminance(fg);
        let lb = hsla_relative_luminance(bg);
        let (hi, lo) = if lf >= lb { (lf, lb) } else { (lb, lf) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn light_rainbow_brackets_and_unmatched_pass_wcag_aa_on_tinted_light_surfaces() {
        let surfaces = [
            ("Tokyo Night Light", static_hex("#E1E2E7")),
            ("Catppuccin Light", static_hex("#EFF1F5")),
            ("Material Light", static_hex("#FAFAFA")),
            ("Pure White", static_hex("#FFFFFF")),
        ];
        let palette = rainbow_palette(false);
        let unmatched = unmatched_bracket_color(false);
        for (surface_name, bg) in surfaces {
            for (idx, fg) in palette.iter().copied().enumerate() {
                let ratio = contrast_between(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "Light rainbow color #{idx} contrast on {surface_name} is {ratio:.2}:1 (< 4.5:1)"
                );
            }
            let unmatched_ratio = contrast_between(unmatched, bg);
            assert!(
                unmatched_ratio >= 4.5,
                "Light unmatched bracket contrast on {surface_name} is {unmatched_ratio:.2}:1 (< 4.5:1)"
            );
        }
    }

    #[test]
    fn rainbow_bracket_cache_matches_cursor_queries_across_positions() {
        let src = "\
fn sample<'a>(items: &'a [i32]) -> Vec<(usize, i32)> {
    let fake = \"({[ignored]})\"; // }
    items.iter().enumerate().map(|(i, v)| (i, *v + (1 + 2))).collect()
}
";
        let active_bg = hsla(0.14, 0.85, 0.58, 0.24);
        let cache = RainbowBracketCache::build(src, true);
        assert!(!cache.is_empty());

        let inside_inner = cache.decorations_for_cursor(2, 54, active_bg);
        let glow_positions: Vec<(u32, u32)> = inside_inner
            .iter()
            .filter(|d| d.class.as_deref() == Some("rounded-sm"))
            .map(|d| (d.range.start.line, d.range.start.column))
            .collect();
        assert_eq!(
            glow_positions,
            vec![(2, 51), (2, 57)],
            "expected innermost `(1 + 2)` pair to glow at line 2 cols 51 & 57"
        );

        let outer_only = cache.decorations_for_cursor(1, 4, active_bg);
        let outer_glow: Vec<(u32, u32)> = outer_only
            .iter()
            .filter(|d| d.class.as_deref() == Some("rounded-sm"))
            .map(|d| (d.range.start.line, d.range.start.column))
            .collect();
        assert_eq!(
            outer_glow,
            vec![(0, 53), (3, 0)],
            "expected outer function braces to glow on line 1"
        );
    }
}
