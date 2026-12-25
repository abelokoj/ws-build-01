//! Universal inline color swatch parser, editor decorations, and Project Color Palette modal.
//!
//! Scans arbitrary source code across all languages (CSS, HTML, JS/TS, Rust, TOML, JSON, YAML,
//! Markdown, Typst, etc.) for color literals (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb()`,
//! `rgba()`, `hsl()`, `hsla()`, `oklch()`, and Typst `luma()`), computes WCAG-contrasting
//! foreground colors, emits native NSH [`EditorDecoration`] ranges, and aggregates a searchable
//! workspace palette modal.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use ecclesia_ui::controls::{ButtonVariant, action_button, close_action_button, pill_badge};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{
    EditorDecoration, EditorGutterMark, EditorPosition, EditorRange, button, input, theme,
};
use nsh_core::element::{BorderCurve, Style, StyleRefinement};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::cursor_motion::{MotionMode, modal_enter_motion};

/// Maximum byte prefix scanned in a single buffer so multi-megabyte files stay instant.
const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// Maximum number of inline color matches emitted per buffer.
const MAX_COLOR_MATCHES: usize = 500;

/// Maximum length in bytes of the argument list inside functional color notations (`rgb(...)`, etc.).
const MAX_FUNC_ARG_BYTES: usize = 96;

/// WCAG relative luminance crossover where near-black text beats pure white text in contrast ratio.
const WCAG_LUMINANCE_THRESHOLD: f64 = 0.179;

/// 8-bit sRGB color with alpha channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba8 {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`, where `255` is fully opaque).
    pub a: u8,
}

impl Rgba8 {
    /// Constructs a new [`Rgba8`] color from 8-bit channels.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Formats this color as uppercase CSS hex (`#RRGGBB` when opaque, `#RRGGBBAA` otherwise).
    #[must_use]
    pub fn to_hex(self) -> String {
        if self.a == u8::MAX {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    /// Formats this color as a CSS `rgb(...)` or `rgba(...)` string.
    #[must_use]
    pub fn to_rgb_string(self) -> String {
        if self.a == u8::MAX {
            format!("rgb({}, {}, {})", self.r, self.g, self.b)
        } else {
            let alpha = f64::from(self.a) / 255.0;
            format!("rgba({}, {}, {}, {alpha:.2})", self.r, self.g, self.b)
        }
    }

    /// Converts this 8-bit sRGB color into NSH's [`Hsla`] representation.
    #[must_use]
    pub fn to_hsla(self) -> Hsla {
        Rgba {
            r: f32::from(self.r) / 255.0,
            g: f32::from(self.g) / 255.0,
            b: f32::from(self.b) / 255.0,
            a: f32::from(self.a) / 255.0,
        }
        .to_hsla()
    }

    /// Computes a crisp, WCAG-readable foreground [`Hsla`] (near-black or pure white) for text
    /// rendered directly over this color swatch.
    #[must_use]
    pub fn contrasting_text_hsla(self) -> Hsla {
        let r = srgb_u8_to_linear(self.r);
        let g = srgb_u8_to_linear(self.g);
        let b = srgb_u8_to_linear(self.b);
        let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if luminance > WCAG_LUMINANCE_THRESHOLD {
            hsla(0.0, 0.0, 0.07, 1.0)
        } else {
            hsla(0.0, 0.0, 1.0, 1.0)
        }
    }
}

/// Single color literal detected inside a source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorMatch {
    /// 0-based line index where the literal appears.
    pub line_0: u32,
    /// Inclusive 0-based UTF-16 starting column within `line_0`.
    pub start_u16: u32,
    /// Exclusive 0-based UTF-16 ending column within `line_0`.
    pub end_u16: u32,
    /// Inclusive UTF-8 byte offset within the full document source.
    pub byte_start: usize,
    /// Exclusive UTF-8 byte offset within the full document source.
    pub byte_end: usize,
    /// `true` when an ASCII space (`' '`) immediately precedes `start_u16`, allowing a clean
    /// `12x12` inline color swatch square right before the literal without shifting
    /// or fragmenting the syntax-highlighted code text.
    pub has_preceding_space: bool,
    /// Exact matched source substring (e.g. `"#3B82F6"`, `"rgb(\"#003366\")"`, `"oklch(0.7 0.15 240)"`).
    pub raw: String,
    /// Parsed 8-bit sRGB color value.
    pub rgba: Rgba8,
}

/// Deduplicated workspace color entry produced by [`scan_project_palette`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectColorEntry {
    /// Canonical uppercase hex representation (`#RRGGBB` or `#RRGGBBAA`).
    pub hex: String,
    /// Parsed 8-bit sRGB color value.
    pub rgba: Rgba8,
    /// Total number of occurrences across all scanned project files.
    pub count: usize,
    /// First workspace file where this color appeared.
    pub sample_file: String,
    /// 0-based line index of the first occurrence in [`Self::sample_file`].
    pub sample_line_0: u32,
    /// Original literal text of the first occurrence.
    pub sample_raw: String,
}

/// Reactive view-model state backing [`project_palette_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectPaletteModalState {
    /// Whether the Project Color Palette modal is currently visible.
    pub open: bool,
    /// Ranked workspace colors returned by [`scan_project_palette`].
    pub entries: Vec<ProjectColorEntry>,
    /// Live case-insensitive filter query matching hex, RGB, raw literal, or filename.
    pub filter: String,
    /// Total number of workspace files scanned to populate [`Self::entries`].
    pub total_files_scanned: usize,
}

/// User actions emitted by [`project_palette_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectPaletteAction {
    /// Copy the formatted hex string (e.g. `"#3B82F6"`) to the clipboard.
    CopyHex(String),
    /// Copy the RGB color value to the clipboard.
    CopyRgb(Rgba8),
    /// Open `file` and jump to 0-based `line_0`.
    JumpToSample {
        /// File path stored on the palette entry.
        file: String,
        /// 0-based line index to reveal.
        line_0: u32,
    },
    /// Dismiss the Project Color Palette modal.
    Close,
}

/// Scans `source` across any language and extracts all recognized color literals with accurate
/// 0-based line numbers and UTF-16 columns.
///
/// Supports `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, `rgb()`, `rgba()` (comma and CSS Color 4
/// space/slash syntaxes), `hsl()`, `hsla()`, `oklch()`, and Typst `luma()`. Large inputs are
/// safely capped at 256 KiB and 500 matches.
#[must_use]
pub fn extract_universal_colors(source: &str) -> Vec<ColorMatch> {
    let scan_slice = truncate_at_char_boundary(source, MAX_SOURCE_BYTES);
    let mut matches = Vec::new();
    let mut line_byte_offset = 0usize;

    for (line_idx, raw_line) in scan_slice.split('\n').enumerate() {
        if matches.len() >= MAX_COLOR_MATCHES {
            break;
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let Ok(line_0) = u32::try_from(line_idx) else {
            break;
        };
        scan_line_colors(line, line_0, line_byte_offset, &mut matches);
        line_byte_offset = line_byte_offset.saturating_add(raw_line.len() + 1);
    }

    matches
}

/// Computes a crisp high-contrast swatch border color so both light colors (`#cccccc`, `#ffffff`)
/// and dark colors (`#003366`, `#000000`) remain clearly bounded on Light and Dark editor themes.
#[must_use]
fn swatch_border_hsla(rgba: Rgba8) -> Hsla {
    let r = srgb_u8_to_linear(rgba.r);
    let g = srgb_u8_to_linear(rgba.g);
    let b = srgb_u8_to_linear(rgba.b);
    let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luminance > WCAG_LUMINANCE_THRESHOLD {
        hsla(0.0, 0.0, 0.30, 0.65)
    } else {
        hsla(0.0, 0.0, 0.72, 0.55)
    }
}

/// Computes the logical square size (`w == h`) of an inline color swatch box so its visual height
/// matches parentheses `(` / `)` and square brackets `[` / `]` at `font_size_pt`.
///
/// Measured against the bundled `Maple Mono NF` metrics (`paren_h / font_size_pt` ~ `1.03`),
/// clamped to `[10.0, 32.0]` logical px so swatches remain balanced across all editor zoom levels.
#[must_use]
pub fn inline_swatch_size_px(font_size_pt: f32) -> f32 {
    let safe_pt = if font_size_pt.is_finite() && font_size_pt > 0.0 {
        font_size_pt
    } else {
        13.0
    };
    (safe_pt * 1.03).round().clamp(10.0, 32.0)
}

/// Builds clean inline color swatch [`EditorDecoration`]s for every
/// color literal in `source` using the default `13pt` editor font size.
///
/// Prefer [`build_color_swatch_decorations_for_font`] whenever the live editor font size is known so
/// swatch boxes scale smoothly alongside parentheses `(` / `)` and brackets `[` / `]`.
#[must_use]
pub fn build_color_swatch_decorations(source: &str) -> Vec<EditorDecoration> {
    build_color_swatch_decorations_for_font(source, 13.0)
}

/// Builds clean inline color swatch [`EditorDecoration`]s from pre-extracted [`ColorMatch`]es,
/// scaling each swatch box to match the height of `(` / `)` and `[` / `]` at `font_size_pt`
/// without re-scanning the document source text.
#[must_use]
pub fn build_color_swatch_decorations_from_matches(
    matches: &[ColorMatch],
    font_size_pt: f32,
) -> Vec<EditorDecoration> {
    if matches.is_empty() {
        return Vec::new();
    }
    let swatch_px = inline_swatch_size_px(font_size_pt);
    let corner_radius = (swatch_px * 0.22).clamp(2.5, 5.0);
    let ml_px = (swatch_px * 0.22).clamp(3.0, 6.0);
    let mr_px = (swatch_px * 0.28).clamp(4.0, 7.0);

    matches
        .iter()
        .map(|m| {
            let mut dec = EditorDecoration::default();
            let fill = m.rgba.to_hsla();
            if m.has_preceding_space && m.start_u16 > 0 {
                dec.range = EditorRange::new(
                    EditorPosition::new(m.line_0, m.start_u16 - 1),
                    EditorPosition::new(m.line_0, m.start_u16),
                );
                dec.label = Some(SharedString::from(" "));
                dec.label_style = Some(Style::from(
                    StyleRefinement::default()
                        .w(px(swatch_px))
                        .h(px(swatch_px))
                        .ml(px(ml_px))
                        .mr(px(mr_px))
                        .rounded(px(corner_radius))
                        .border_curve(BorderCurve::Continuous)
                        .bg(fill)
                        .border_1()
                        .border_color(swatch_border_hsla(m.rgba)),
                ));
            } else {
                dec.range = EditorRange::new(
                    EditorPosition::new(m.line_0, m.start_u16),
                    EditorPosition::new(m.line_0, m.end_u16),
                );
                dec.style = Some(Style::from(
                    StyleRefinement::default()
                        .underline()
                        .text_decoration_color(fill)
                        .text_decoration_thickness(px(2.0)),
                ));
                let mut gutter = EditorGutterMark::default();
                gutter.style = Some(Style::from(
                    StyleRefinement::default().bg(fill).rounded(px(2.0)),
                ));
                dec.gutter = Some(gutter);
            }
            dec
        })
        .collect()
}

/// Builds clean inline color swatch [`EditorDecoration`]s for every
/// color literal in `source`, scaling each swatch box to match the height of `(` / `)` and
/// `[` / `]` at `font_size_pt`:
///
/// - When preceded by a space (e.g. `blue1 = rgb("#003366")`, `color: #0d5384`), replaces that
///   single space with a crisp bordered color swatch square sized via [`inline_swatch_size_px`]
///   right before the literal while keeping the code text itself clean and syntax-highlighted.
/// - When not preceded by a space (e.g. `fill:rgb("#003366")` or column 0), emits a crisp `2px`
///   colored underline and a matching gutter swatch mark with zero fragmented background pills.
#[must_use]
pub fn build_color_swatch_decorations_for_font(
    source: &str,
    font_size_pt: f32,
) -> Vec<EditorDecoration> {
    let matches = extract_universal_colors(source);
    build_color_swatch_decorations_from_matches(&matches, font_size_pt)
}

/// Finds a color literal whose dedicated inline swatch square was clicked at `(line_0, col_u16)`.
///
/// Crucially, clicking *inside* the literal text (`rgb("#003|366")`, i.e. `col_u16 > start_u16`)
/// returns `None` so normal caret placement and text editing are never interrupted by a popup.
#[must_use]
pub fn find_color_match_at_swatch_click(
    source: &str,
    line_0: u32,
    col_u16: u32,
) -> Option<ColorMatch> {
    extract_universal_colors(source).into_iter().find(|m| {
        m.line_0 == line_0
            && m.has_preceding_space
            && m.start_u16 > 0
            && (col_u16 == m.start_u16 - 1 || col_u16 == m.start_u16)
    })
}

/// Finds any color literal covering `byte_offset` in `source` (used by `Ctrl+Alt+C`,
/// `Alt+Click`, and the right-click **Pick Color Literal** action across all languages).
#[must_use]
pub fn find_color_match_at_byte(source: &str, byte_offset: usize) -> Option<ColorMatch> {
    extract_universal_colors(source).into_iter().find(|m| {
        let swatch_start = if m.has_preceding_space {
            m.byte_start.saturating_sub(1)
        } else {
            m.byte_start
        };
        byte_offset >= swatch_start && byte_offset <= m.byte_end
    })
}

/// Formats `(r, g, b, a)` back into the original literal's syntax style across Typst (`rgb("#hex")`,
/// `rgb("hex")`, `rgb(r, g, b)`, `luma(...)`, `oklch(...)`) and CSS/code (`#hex`, `rgb(...)`,
/// `rgba(...)`, `hsl(...)`, `hsla(...)`).
#[must_use]
pub fn format_universal_color_literal(original: &str, r: u8, g: u8, b: u8, a: u8) -> String {
    let trimmed = original.trim();
    let lower = trimmed.to_ascii_lowercase();

    // 1. Typst `rgb("#003366")` or `rgb("ff00aa")` (hex string inside `rgb(...)`)
    if lower.starts_with("rgb(") && (trimmed.contains('"') || trimmed.contains('\'')) {
        let quote = if trimmed.contains('\'') && !trimmed.contains('"') {
            '\''
        } else {
            '"'
        };
        let has_hash = trimmed.contains('#');
        let uppercase = trimmed
            .chars()
            .skip_while(|&c| c != quote)
            .skip(1)
            .take_while(|&c| c != quote)
            .any(|c| matches!(c, 'A'..='F'));
        let hex = match (a == u8::MAX, uppercase) {
            (true, true) => format!("{r:02X}{g:02X}{b:02X}"),
            (true, false) => format!("{r:02x}{g:02x}{b:02x}"),
            (false, true) => format!("{r:02X}{g:02X}{b:02X}{a:02X}"),
            (false, false) => format!("{r:02x}{g:02x}{b:02x}{a:02x}"),
        };
        return if has_hash {
            format!("rgb({quote}#{hex}{quote})")
        } else {
            format!("rgb({quote}{hex}{quote})")
        };
    }

    // 2. Typst `luma(...)` or `oklch(...)`
    if lower.starts_with("luma(") || lower.starts_with("oklch(") {
        return ecclesia_typst::format_typst_color_literal(trimmed, r, g, b);
    }

    // 3. CSS / code `#RRGGBB` / `#RRGGBBAA`
    if trimmed.starts_with('#') {
        let uppercase = trimmed.chars().any(|c| matches!(c, 'A'..='F'));
        return match (a == u8::MAX, uppercase) {
            (true, true) => format!("#{r:02X}{g:02X}{b:02X}"),
            (true, false) => format!("#{r:02x}{g:02x}{b:02x}"),
            (false, true) => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
            (false, false) => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
        };
    }

    // 4. CSS `hsl(...)` / `hsla(...)`
    if lower.starts_with("hsl(") || lower.starts_with("hsla(") {
        let hsla = Rgba8::new(r, g, b, a).to_hsla();
        let h_deg = (hsla.h * 360.0).round() as u32 % 360;
        let s_pct = (hsla.s * 100.0).round() as u32;
        let l_pct = (hsla.l * 100.0).round() as u32;
        return if a == u8::MAX && !lower.starts_with("hsla(") {
            format!("hsl({h_deg}, {s_pct}%, {l_pct}%)")
        } else {
            let alpha = f64::from(a) / 255.0;
            format!("hsla({h_deg}, {s_pct}%, {l_pct}%, {alpha:.2})")
        };
    }

    // 5. CSS `rgba(...)` or numeric `rgb(r, g, b)`
    if lower.starts_with("rgba(") {
        let alpha = f64::from(a) / 255.0;
        return format!("rgba({r}, {g}, {b}, {alpha:.2})");
    }
    if lower.starts_with("rgb(") {
        return if a == u8::MAX {
            format!("rgb({r}, {g}, {b})")
        } else {
            format!("rgb({r}, {g}, {b}, {a})")
        };
    }

    ecclesia_typst::format_typst_color_literal(trimmed, r, g, b)
}

/// Scans a collection of `(file_path, file_source)` pairs, deduplicates colors by [`Rgba8`],
/// ranks them by descending occurrence frequency (breaking ties by ascending hex code), and
/// returns up to `max_colors` entries.
#[must_use]
pub fn scan_project_palette(
    files: &[(String, String)],
    max_colors: usize,
) -> Vec<ProjectColorEntry> {
    if max_colors == 0 {
        return Vec::new();
    }

    let mut by_color: HashMap<Rgba8, ProjectColorEntry> = HashMap::new();
    for (file_path, contents) in files {
        for matched in extract_universal_colors(contents) {
            by_color
                .entry(matched.rgba)
                .and_modify(|entry| entry.count = entry.count.saturating_add(1))
                .or_insert_with(|| ProjectColorEntry {
                    hex: matched.rgba.to_hex(),
                    rgba: matched.rgba,
                    count: 1,
                    sample_file: file_path.clone(),
                    sample_line_0: matched.line_0,
                    sample_raw: matched.raw,
                });
        }
    }

    let mut ranked: Vec<ProjectColorEntry> = by_color.into_values().collect();
    ranked.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.hex.cmp(&b.hex)));
    ranked.truncate(max_colors);
    ranked
}

/// Renders the centered `760 px × 520 px` Project Color Palette modal.
///
/// Includes a live filter bar, a 2-column scrollable grid of swatch cards with hex/RGB readouts,
/// occurrence count badges, sample `file:line` labels, and clickable **Copy Hex**, **Copy RGB**,
/// and **Jump** buttons. Pressing `Esc` or clicking outside dismisses the modal.
pub(crate) fn project_palette_modal_view(
    state: Signal<ProjectPaletteModalState>,
    on_action: impl Fn(ProjectPaletteAction) + Copy + 'static,
) -> impl IntoElement {
    on_key_with(
        "escape",
        KeyOptions {
            scope: KeyScope::App,
            when: When::Always,
            repeat: false,
            pass_through: false,
            for_focus: false,
            over_focused: OverFocused::Always,
        },
        move |_| on_action(ProjectPaletteAction::Close),
    );

    let modal_motion = modal_enter_motion(MotionMode::resolve(true, false, reduce_motion()));

    view()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.34))
        .child(
            button()
                .accessibility_label("Dismiss Project Color Palette")
                .on_press(move || on_action(ProjectPaletteAction::Close))
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("project-palette-modal")
                .w(px(760.0))
                .h(px(520.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .overflow_hidden()
                // 1. Header Bar
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().sidebar)
                        .child(icon_view(Icon::Palette, 15.0))
                        .child(
                            text("Project Color Palette")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge("swatches"))
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            state.with(|s| {
                                format!(
                                    "{} colors | {} files",
                                    s.entries.len(),
                                    s.total_files_scanned
                                )
                            })
                        }))
                        .child(close_action_button(
                            "Close",
                            "Close Project Color Palette (Esc)",
                            move || on_action(ProjectPaletteAction::Close),
                        )),
                )
                // 2. Live Filter Input
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .child(
                            view()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(move || theme().input)
                                .bg(move || theme().background)
                                .flex_row()
                                .items_center()
                                .pl(px(10.0))
                                .gap_2()
                                .child(icon_view(Icon::Search, 14.0))
                                .child(
                                    input()
                                        .value(move || state.with(|s| s.filter.clone()))
                                        .on_change(move |next: &str| {
                                            state.update(|s| s.filter = next.to_owned());
                                        })
                                        .placeholder(
                                            "Filter by #hex, rgb(...), literal, or file path...",
                                        )
                                        .placeholder_color(|| color(theme().muted_foreground))
                                        .caret_color(|| color(theme().primary))
                                        .auto_correct(false)
                                        .auto_focus(true)
                                        .flex_1()
                                        .h(px(34.0))
                                        .pr(px(10.0))
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .text_color(move || theme().foreground),
                                ),
                        ),
                )
                // 3. Scrollable Swatch Grid
                .child(
                    scroll().smooth_wheel(true).flex_1().child(
                        view()
                            .flex_col()
                            .p_3()
                            .gap_2()
                            .child(when(
                                move || state.with(|s| filtered_palette_entries(s).is_empty()),
                                move || {
                                    view().p_4().items_center().justify_center().child(
                                        text(move || {
                                            state.with(|s| {
                                                if s.entries.is_empty() {
                                                    "No color literals found in the scanned workspace files."
                                                        .to_owned()
                                                } else {
                                                    format!(
                                                        "No palette colors match \"{}\".",
                                                        s.filter.trim()
                                                    )
                                                }
                                            })
                                        })
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    )
                                },
                            ))
                            .child(
                                view().grid().grid_cols(2u16).gap_2().child(each(
                                    move || state.with(filtered_palette_entries),
                                    |entry| {
                                        format!(
                                            "{}:{}:{}:{}",
                                            entry.hex,
                                            entry.count,
                                            entry.sample_file,
                                            entry.sample_line_0
                                        )
                                    },
                                    move |row_sig, _| {
                                        let entry = row_sig.get_untracked();
                                        palette_swatch_card(entry, on_action)
                                    },
                                )),
                            ),
                    ),
                ),
        )
}

/// Renders one color swatch card inside [`project_palette_modal_view`].
fn palette_swatch_card(
    entry: ProjectColorEntry,
    on_action: impl Fn(ProjectPaletteAction) + Copy + 'static,
) -> impl IntoElement {
    let swatch_bg = entry.rgba.to_hsla();
    let swatch_fg = entry.rgba.contrasting_text_hsla();
    let hex_for_copy = entry.hex.clone();
    let rgba_for_copy = entry.rgba;
    let rgb_label = entry.rgba.to_rgb_string();
    let count_badge = format!("{}×", entry.count);
    let sample_loc = format!("{}:{}", entry.sample_file, entry.sample_line_0 + 1);
    let jump_file = entry.sample_file;
    let jump_line = entry.sample_line_0;

    view()
        .p(px(10.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .flex_col()
        .gap_2()
        // Top row: swatch preview square + metadata
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    view()
                        .w(px(52.0))
                        .h(px(52.0))
                        .flex_shrink_0()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(swatch_bg)
                        .items_center()
                        .justify_center()
                        .child(
                            text("Aa")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(swatch_fg),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(entry.hex)
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().card_foreground),
                                )
                                .child(view().flex_1())
                                .child(pill_badge(count_badge)),
                        )
                        .child(
                            text(rgb_label)
                                .text_size(px(11.0))
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(sample_loc)
                                .text_size(px(11.0))
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        // Bottom row: quick copy and jump actions
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(action_button(
                    "Copy Hex",
                    ButtonVariant::Secondary,
                    move || on_action(ProjectPaletteAction::CopyHex(hex_for_copy.clone())),
                ))
                .child(action_button(
                    "Copy RGB",
                    ButtonVariant::Secondary,
                    move || on_action(ProjectPaletteAction::CopyRgb(rgba_for_copy)),
                ))
                .child(view().flex_1())
                .child(action_button("Jump", ButtonVariant::Ghost, move || {
                    on_action(ProjectPaletteAction::JumpToSample {
                        file: jump_file.clone(),
                        line_0: jump_line,
                    });
                })),
        )
}

/// Returns entries matching `state.filter` (case-insensitive substring match).
fn filtered_palette_entries(state: &ProjectPaletteModalState) -> Vec<ProjectColorEntry> {
    let needle = state.filter.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return state.entries.clone();
    }
    state
        .entries
        .iter()
        .filter(|entry| {
            entry.hex.to_ascii_lowercase().contains(&needle)
                || entry
                    .rgba
                    .to_rgb_string()
                    .to_ascii_lowercase()
                    .contains(&needle)
                || entry.sample_file.to_ascii_lowercase().contains(&needle)
                || entry.sample_raw.to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

// ============================================================================
// Pure-Rust Universal Color Scanner & Color-Space Math
// ============================================================================

/// Scans a single source line and appends all valid color matches into `out`.
fn scan_line_colors(line: &str, line_0: u32, line_byte_offset: usize, out: &mut Vec<ColorMatch>) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut u16_col = 0u32;

    while i < len && out.len() < MAX_COLOR_MATCHES {
        let b = bytes[i];

        if b == b'#'
            && let Some((end_byte, rgba)) = try_parse_hex_at(line, i)
        {
            let span_u16 = count_utf16(&line[i..end_byte]);
            let has_preceding_space = i > 0 && bytes[i - 1] == b' ';
            out.push(ColorMatch {
                line_0,
                start_u16: u16_col,
                end_u16: u16_col.saturating_add(span_u16),
                byte_start: line_byte_offset + i,
                byte_end: line_byte_offset + end_byte,
                has_preceding_space,
                raw: line[i..end_byte].to_owned(),
                rgba,
            });
            u16_col = u16_col.saturating_add(span_u16);
            i = end_byte;
            continue;
        }

        if matches!(b, b'r' | b'R' | b'h' | b'H' | b'o' | b'O' | b'l' | b'L')
            && let Some((end_byte, rgba)) = try_parse_functional_at(line, i)
        {
            let span_u16 = count_utf16(&line[i..end_byte]);
            let has_preceding_space = i > 0 && bytes[i - 1] == b' ';
            out.push(ColorMatch {
                line_0,
                start_u16: u16_col,
                end_u16: u16_col.saturating_add(span_u16),
                byte_start: line_byte_offset + i,
                byte_end: line_byte_offset + end_byte,
                has_preceding_space,
                raw: line[i..end_byte].to_owned(),
                rgba,
            });
            u16_col = u16_col.saturating_add(span_u16);
            i = end_byte;
            continue;
        }

        let Some(ch) = line[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
        u16_col = u16_col.saturating_add(u32::try_from(ch.len_utf16()).unwrap_or(1));
    }
}

/// Attempts to parse `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` starting at byte offset `start`.
fn try_parse_hex_at(line: &str, start: usize) -> Option<(usize, Rgba8)> {
    // Reject `#` embedded inside identifiers or URL path fragments (`foo#123`, `r#abc`).
    if let Some(prev) = line[..start].chars().next_back()
        && is_ident_char(prev)
    {
        return None;
    }

    let bytes = line.as_bytes();
    let hex_start = start + 1;
    let mut hex_end = hex_start;
    while hex_end < bytes.len() && bytes[hex_end].is_ascii_hexdigit() {
        hex_end += 1;
    }

    // Reject trailing alphanumeric/underscore characters (`#123456g`, `#fff_bar`).
    if let Some(next) = line[hex_end..].chars().next()
        && is_ident_char(next)
    {
        return None;
    }

    let hex = &bytes[hex_start..hex_end];
    let rgba = match hex.len() {
        3 => Rgba8::new(
            hex_nibble(hex[0])? * 17,
            hex_nibble(hex[1])? * 17,
            hex_nibble(hex[2])? * 17,
            255,
        ),
        4 => Rgba8::new(
            hex_nibble(hex[0])? * 17,
            hex_nibble(hex[1])? * 17,
            hex_nibble(hex[2])? * 17,
            hex_nibble(hex[3])? * 17,
        ),
        6 => Rgba8::new(
            hex_byte(hex[0], hex[1])?,
            hex_byte(hex[2], hex[3])?,
            hex_byte(hex[4], hex[5])?,
            255,
        ),
        8 => Rgba8::new(
            hex_byte(hex[0], hex[1])?,
            hex_byte(hex[2], hex[3])?,
            hex_byte(hex[4], hex[5])?,
            hex_byte(hex[6], hex[7])?,
        ),
        _ => return None,
    };

    Some((hex_end, rgba))
}

/// Functional color notation kinds supported by [`try_parse_functional_at`].
#[derive(Debug, Clone, Copy)]
enum ColorFuncKind {
    Rgb,
    Hsl,
    Oklch,
    Luma,
}

/// Attempts to parse `rgb()`, `rgba()`, `hsl()`, `hsla()`, `oklch()`, or `luma()` at `start`.
fn try_parse_functional_at(line: &str, start: usize) -> Option<(usize, Rgba8)> {
    if let Some(prev) = line[..start].chars().next_back()
        && is_ident_char(prev)
    {
        return None;
    }

    let rest = &line[start..];
    let (prefix_len, kind) = match_color_func_prefix(rest)?;
    let arg_start = start + prefix_len;
    let search_end = (arg_start + MAX_FUNC_ARG_BYTES).min(line.len());
    let arg_window = &line.as_bytes()[arg_start..search_end];

    let mut close_rel = None;
    for (offset, &byte) in arg_window.iter().enumerate() {
        if byte == b'(' {
            return None;
        }
        if byte == b')' {
            close_rel = Some(offset);
            break;
        }
    }
    let close_byte = arg_start + close_rel?;
    let inner = line[arg_start..close_byte].trim();
    if inner.is_empty() {
        return None;
    }

    let rgba = match kind {
        ColorFuncKind::Rgb => parse_rgb_args(inner)?,
        ColorFuncKind::Hsl => parse_hsl_args(inner)?,
        ColorFuncKind::Oklch => parse_oklch_args(inner)?,
        ColorFuncKind::Luma => parse_luma_args(inner)?,
    };

    Some((close_byte + 1, rgba))
}

/// Matches a case-insensitive functional color prefix including its opening `(`.
fn match_color_func_prefix(rest: &str) -> Option<(usize, ColorFuncKind)> {
    const PREFIXES: [(&str, ColorFuncKind); 6] = [
        ("rgba(", ColorFuncKind::Rgb),
        ("rgb(", ColorFuncKind::Rgb),
        ("hsla(", ColorFuncKind::Hsl),
        ("hsl(", ColorFuncKind::Hsl),
        ("oklch(", ColorFuncKind::Oklch),
        ("luma(", ColorFuncKind::Luma),
    ];

    for (prefix, kind) in PREFIXES {
        if rest.len() >= prefix.len()
            && rest.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        {
            return Some((prefix.len(), kind));
        }
    }
    None
}

/// Splits a 3-channel functional color argument list (comma or CSS Color 4 space/slash syntax).
fn split_three_channel_args(inner: &str) -> Option<([&str; 3], Option<&str>)> {
    if inner.contains('/') {
        let mut slash_parts = inner.split('/');
        let before = slash_parts.next()?.trim();
        let after = slash_parts.next()?.trim();
        if slash_parts.next().is_some() || after.is_empty() || before.contains(',') {
            return None;
        }
        let channels: Vec<&str> = before.split_ascii_whitespace().collect();
        if channels.len() != 3 {
            return None;
        }
        return Some(([channels[0], channels[1], channels[2]], Some(after)));
    }

    if inner.contains(',') {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        return match parts.as_slice() {
            [c0, c1, c2] => Some(([*c0, *c1, *c2], None)),
            [c0, c1, c2, a] => Some(([*c0, *c1, *c2], Some(*a))),
            _ => None,
        };
    }

    let parts: Vec<&str> = inner.split_ascii_whitespace().collect();
    match parts.as_slice() {
        [c0, c1, c2] => Some(([*c0, *c1, *c2], None)),
        _ => None,
    }
}

/// Parses `rgb(...)` / `rgba(...)` arguments, including Typst quoted hex strings (`rgb("#003366")`,
/// `rgb("ff00aa")`, `rgb("#003366cc")`) and CSS/Typst numeric channel lists (`rgb(10, 20, 30)`).
fn parse_rgb_args(inner: &str) -> Option<Rgba8> {
    let trimmed = inner.trim();
    if trimmed.len() >= 5
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        let raw_hex = trimmed[1..trimmed.len() - 1].trim();
        let digits = raw_hex.strip_prefix('#').unwrap_or(raw_hex).as_bytes();
        if digits.iter().all(u8::is_ascii_hexdigit) {
            return match digits.len() {
                3 => Some(Rgba8::new(
                    hex_nibble(digits[0])? * 17,
                    hex_nibble(digits[1])? * 17,
                    hex_nibble(digits[2])? * 17,
                    255,
                )),
                4 => Some(Rgba8::new(
                    hex_nibble(digits[0])? * 17,
                    hex_nibble(digits[1])? * 17,
                    hex_nibble(digits[2])? * 17,
                    hex_nibble(digits[3])? * 17,
                )),
                6 => Some(Rgba8::new(
                    hex_byte(digits[0], digits[1])?,
                    hex_byte(digits[2], digits[3])?,
                    hex_byte(digits[4], digits[5])?,
                    255,
                )),
                8 => Some(Rgba8::new(
                    hex_byte(digits[0], digits[1])?,
                    hex_byte(digits[2], digits[3])?,
                    hex_byte(digits[4], digits[5])?,
                    hex_byte(digits[6], digits[7])?,
                )),
                _ => None,
            };
        }
    }

    let ([r_tok, g_tok, b_tok], a_tok) = split_three_channel_args(inner)?;
    let r = parse_u8_or_percent_channel(r_tok)?;
    let g = parse_u8_or_percent_channel(g_tok)?;
    let b = parse_u8_or_percent_channel(b_tok)?;
    let a = match a_tok {
        Some(tok) => parse_alpha_channel(tok)?,
        None => 255,
    };
    Some(Rgba8::new(r, g, b, a))
}

/// Parses `hsl(...)` / `hsla(...)` arguments.
fn parse_hsl_args(inner: &str) -> Option<Rgba8> {
    let ([h_tok, s_tok, l_tok], a_tok) = split_three_channel_args(inner)?;
    let h = parse_angle_degrees(h_tok)?;
    let s = parse_percent_unit_interval(s_tok)?;
    let l = parse_percent_unit_interval(l_tok)?;
    let a = match a_tok {
        Some(tok) => parse_alpha_channel(tok)?,
        None => 255,
    };
    let (r, g, b) = hsl_to_rgb8(h, s, l);
    Some(Rgba8::new(r, g, b, a))
}

/// Parses `oklch(...)` arguments (`L C H` or `L%, C, Hdeg` with optional alpha).
fn parse_oklch_args(inner: &str) -> Option<Rgba8> {
    let ([l_tok, c_tok, h_tok], a_tok) = split_three_channel_args(inner)?;
    let l = parse_oklch_lightness(l_tok)?;
    let c = parse_oklch_chroma(c_tok)?;
    let h = parse_angle_degrees(h_tok)?;
    let a = match a_tok {
        Some(tok) => parse_alpha_channel(tok)?,
        None => 255,
    };
    let (r, g, b) = oklch_to_rgb8(l, c, h);
    Some(Rgba8::new(r, g, b, a))
}

/// Parses Typst `luma(v)` / `luma(v%)` / `luma(v, a)` grayscale arguments.
fn parse_luma_args(inner: &str) -> Option<Rgba8> {
    let (gray_tok, alpha_tok) = if inner.contains('/') {
        let mut parts = inner.split('/');
        let g = parts.next()?.trim();
        let a = parts.next()?.trim();
        if parts.next().is_some() || g.is_empty() || a.is_empty() {
            return None;
        }
        (g, Some(a))
    } else if inner.contains(',') {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        match parts.as_slice() {
            [g] => (*g, None),
            [g, a] => (*g, Some(*a)),
            _ => return None,
        }
    } else {
        let parts: Vec<&str> = inner.split_ascii_whitespace().collect();
        match parts.as_slice() {
            [g] => (*g, None),
            _ => return None,
        }
    };

    let gray = parse_u8_or_percent_channel(gray_tok)?;
    let alpha = match alpha_tok {
        Some(tok) => parse_alpha_channel(tok)?,
        None => 255,
    };
    Some(Rgba8::new(gray, gray, gray, alpha))
}

/// Parses a `0..=255` numeric channel or a `0%..=100%` percentage channel into `u8`.
fn parse_u8_or_percent_channel(token: &str) -> Option<u8> {
    if let Some(pct) = token.strip_suffix('%') {
        let value: f64 = pct.trim().parse().ok()?;
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return None;
        }
        return Some(float_unit_to_u8(value / 100.0));
    }
    let value: f64 = token.parse().ok()?;
    if !value.is_finite() || !(0.0..=255.0).contains(&value) {
        return None;
    }
    Some(value.clamp(0.0, 255.0).round() as u8)
}

/// Parses an alpha token (`0.0..=1.0`, `0%..=100%`, or Typst byte alpha `1 < v <= 255`).
fn parse_alpha_channel(token: &str) -> Option<u8> {
    if let Some(pct) = token.strip_suffix('%') {
        let value: f64 = pct.trim().parse().ok()?;
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return None;
        }
        return Some(float_unit_to_u8(value / 100.0));
    }
    let value: f64 = token.parse().ok()?;
    if !value.is_finite() || !(0.0..=255.0).contains(&value) {
        return None;
    }
    if value <= 1.0 {
        Some(float_unit_to_u8(value))
    } else {
        Some(value.clamp(0.0, 255.0).round() as u8)
    }
}

/// Parses a percentage (`0%..=100%`) or CSS Color 4 bare number (`0..=100`) into `0.0..=1.0`.
fn parse_percent_unit_interval(token: &str) -> Option<f64> {
    let raw = token.strip_suffix('%').unwrap_or(token).trim();
    let value: f64 = raw.parse().ok()?;
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return None;
    }
    Some(value / 100.0)
}

/// Parses OKLCH lightness (`0%..=100%` or `0.0..=1.0`) into `0.0..=1.0`.
fn parse_oklch_lightness(token: &str) -> Option<f64> {
    if let Some(pct) = token.strip_suffix('%') {
        let value: f64 = pct.trim().parse().ok()?;
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return None;
        }
        return Some(value / 100.0);
    }
    let value: f64 = token.parse().ok()?;
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return None;
    }
    Some(value)
}

/// Parses OKLCH chroma (`>= 0.0`, or CSS Color 4 percentage where `100% = 0.4`).
fn parse_oklch_chroma(token: &str) -> Option<f64> {
    if let Some(pct) = token.strip_suffix('%') {
        let value: f64 = pct.trim().parse().ok()?;
        if !value.is_finite() || !(0.0..=150.0).contains(&value) {
            return None;
        }
        return Some((value / 100.0) * 0.4);
    }
    let value: f64 = token.parse().ok()?;
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return None;
    }
    Some(value)
}

/// Parses a CSS angle token (`deg`, `rad`, `grad`, `turn`, or bare degrees) into degrees.
fn parse_angle_degrees(token: &str) -> Option<f64> {
    let lower = token.to_ascii_lowercase();
    let (num_str, multiplier) = if let Some(s) = lower.strip_suffix("deg") {
        (s, 1.0)
    } else if let Some(s) = lower.strip_suffix("grad") {
        (s, 0.9)
    } else if let Some(s) = lower.strip_suffix("rad") {
        (s, 180.0 / std::f64::consts::PI)
    } else if let Some(s) = lower.strip_suffix("turn") {
        (s, 360.0)
    } else {
        (lower.as_str(), 1.0)
    };
    let value: f64 = num_str.trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(value * multiplier)
}

/// Converts CSS Color 4 HSL (`h` in degrees, `s` and `l` in `0.0..=1.0`) to sRGB8.
fn hsl_to_rgb8(h_deg: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let h = h_deg.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let q = s * l.min(1.0 - l);
    let channel = |n: f64| -> u8 {
        let k = (n + h / 30.0) % 12.0;
        let v = l - q * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        float_unit_to_u8(v)
    };
    (channel(0.0), channel(8.0), channel(4.0))
}

/// Converts OKLCH (`l` in `0..=1`, `c >= 0`, `h_deg` in degrees) to sRGB8 via OKLab & linear sRGB.
fn oklch_to_rgb8(l: f64, c: f64, h_deg: f64) -> (u8, u8, u8) {
    let h_rad = h_deg.to_radians();
    let a = c * h_rad.cos();
    let b = c * h_rad.sin();

    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;

    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;

    let r_lin = 4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3;
    let g_lin = -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3;
    let b_lin = -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3;

    (
        linear_srgb_to_u8(r_lin),
        linear_srgb_to_u8(g_lin),
        linear_srgb_to_u8(b_lin),
    )
}

/// Converts one linear sRGB channel into gamma-encoded 8-bit sRGB.
fn linear_srgb_to_u8(linear: f64) -> u8 {
    let clamped = linear.clamp(0.0, 1.0);
    let srgb = if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    float_unit_to_u8(srgb)
}

/// Converts one 8-bit sRGB channel into WCAG linear luminance space.
fn srgb_u8_to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a unit-interval float (`0.0..=1.0`) to a rounded `u8`.
fn float_unit_to_u8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Parses one ASCII hex digit into `0..=15`.
fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parses two ASCII hex digits into a single byte.
fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((hex_nibble(hi)? << 4) | hex_nibble(lo)?)
}

/// Returns `true` for identifier characters that prevent boundary matches around colors.
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Counts UTF-16 code units in `slice`, saturating at `u32::MAX`.
fn count_utf16(slice: &str) -> u32 {
    u32::try_from(slice.encode_utf16().count()).unwrap_or(u32::MAX)
}

/// Truncates `text` to at most `max_bytes` bytes without splitting a UTF-8 code point.
fn truncate_at_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_3_4_6_8_and_rejects_identifier_false_positives() {
        let src = "\
color: #f0a;
bg: #0f8a;
accent: #1e293b;
overlay: #1e293b80;
ignored: foo#123 bar#abcdef #12345 #123456g r#abc https://x.dev/a#deadbe
";
        let found = extract_universal_colors(src);
        assert_eq!(found.len(), 4);

        assert_eq!(found[0].raw, "#f0a");
        assert_eq!(found[0].rgba, Rgba8::new(255, 0, 170, 255));
        assert_eq!(found[0].rgba.to_hex(), "#FF00AA");

        assert_eq!(found[1].raw, "#0f8a");
        assert_eq!(found[1].rgba, Rgba8::new(0, 255, 136, 170));
        assert_eq!(found[1].rgba.to_hex(), "#00FF88AA");

        assert_eq!(found[2].raw, "#1e293b");
        assert_eq!(found[2].rgba, Rgba8::new(30, 41, 59, 255));

        assert_eq!(found[3].raw, "#1e293b80");
        assert_eq!(found[3].rgba, Rgba8::new(30, 41, 59, 128));
    }

    #[test]
    fn parses_rgb_and_rgba_comma_and_css4_space_slash_syntax() {
        let src = "\
a: rgb(255, 128, 0);
b: rgba(16, 32, 64, 0.5);
c: rgb(255 128 0 / 0.5);
d: rgb(100%, 50%, 0%);
e: rgba(255 0 128 / 25%);
";
        let found = extract_universal_colors(src);
        assert_eq!(found.len(), 5);

        assert_eq!(found[0].rgba, Rgba8::new(255, 128, 0, 255));
        assert_eq!(found[1].rgba, Rgba8::new(16, 32, 64, 128));
        assert_eq!(found[2].rgba, Rgba8::new(255, 128, 0, 128));
        assert_eq!(found[3].rgba, Rgba8::new(255, 128, 0, 255));
        assert_eq!(found[4].rgba, Rgba8::new(255, 0, 128, 64));
    }

    #[test]
    fn parses_hsl_and_hsla_accurately() {
        let src = "\
red: hsl(0, 100%, 50%);
green: hsl(120deg, 100%, 50%);
blue: hsla(240, 100%, 50%, 0.5);
cyan: hsl(0.5turn 100% 50% / 100%);
";
        let found = extract_universal_colors(src);
        assert_eq!(found.len(), 4);

        assert_eq!(found[0].rgba, Rgba8::new(255, 0, 0, 255));
        assert_eq!(found[1].rgba, Rgba8::new(0, 255, 0, 255));
        assert_eq!(found[2].rgba, Rgba8::new(0, 0, 255, 128));
        assert_eq!(found[3].rgba, Rgba8::new(0, 255, 255, 255));
    }

    #[test]
    fn parses_oklch_and_typst_luma_accurately() {
        let src = "\
black: oklch(0 0 0);
white: oklch(1 0 0);
red: oklch(62.796%, 0.25768, 29.234deg);
gray_byte: luma(128);
gray_pct: luma(50%);
gray_alpha: luma(200, 50%);
";
        let found = extract_universal_colors(src);
        assert_eq!(found.len(), 6);

        assert_eq!(found[0].rgba, Rgba8::new(0, 0, 0, 255));
        assert_eq!(found[1].rgba, Rgba8::new(255, 255, 255, 255));
        // Pure sRGB red in OKLCH converts within ±1 LSB.
        assert!(found[2].rgba.r >= 253);
        assert!(found[2].rgba.g <= 2);
        assert!(found[2].rgba.b <= 2);
        assert_eq!(found[2].rgba.a, 255);

        assert_eq!(found[3].rgba, Rgba8::new(128, 128, 128, 255));
        assert_eq!(found[4].rgba, Rgba8::new(128, 128, 128, 255));
        assert_eq!(found[5].rgba, Rgba8::new(200, 200, 200, 128));
    }

    #[test]
    fn contrasting_text_hsla_selects_dark_on_light_and_white_on_dark() {
        let on_white = Rgba8::new(255, 255, 255, 255).contrasting_text_hsla();
        let on_yellow = Rgba8::new(255, 255, 0, 255).contrasting_text_hsla();
        let on_black = Rgba8::new(0, 0, 0, 255).contrasting_text_hsla();
        let on_navy = Rgba8::new(15, 23, 42, 255).contrasting_text_hsla();

        assert!(on_white.l < 0.2, "expected dark text over white");
        assert!(on_yellow.l < 0.2, "expected dark text over yellow");
        assert!(on_black.l > 0.9, "expected white text over black");
        assert!(on_navy.l > 0.9, "expected white text over navy");
    }

    #[test]
    fn utf16_columns_account_for_surrogate_pairs_and_decorations_match_ranges() {
        // 🎨 is 2 UTF-16 code units, space is 1 -> `#ff00aa` spans UTF-16 columns 3..10.
        let src = "🎨 #ff00aa\nline2 rgb(10, 20, 30)";
        let found = extract_universal_colors(src);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].line_0, 0);
        assert_eq!(found[0].start_u16, 3);
        assert_eq!(found[0].end_u16, 10);

        assert_eq!(found[1].line_0, 1);
        assert_eq!(found[1].start_u16, 6);
        assert_eq!(found[1].end_u16, 21);

        let decs = build_color_swatch_decorations(src);
        assert_eq!(decs.len(), 2);
        // Preceding space at col 2..3 is replaced with a crisp 12x12 inline swatch square.
        assert_eq!(
            decs[0].range,
            EditorRange::new(EditorPosition::new(0, 2), EditorPosition::new(0, 3))
        );
        assert!(decs[0].label.is_some());
        assert!(decs[0].label_style.is_some());
        assert!(decs[0].style.is_none());

        // Clicking on the swatch square triggers hit; clicking inside `#ff00aa` does not.
        assert!(find_color_match_at_swatch_click(src, 0, 2).is_some());
        assert!(find_color_match_at_swatch_click(src, 0, 3).is_some());
        assert!(find_color_match_at_swatch_click(src, 0, 6).is_none());

        // No preceding space falls back to crisp colored underline + gutter swatch (never pills).
        let tight = "fill:rgb(\"#003366\")";
        let tight_decs = build_color_swatch_decorations(tight);
        assert_eq!(tight_decs.len(), 1);
        assert!(tight_decs[0].label.is_none());
        assert!(tight_decs[0].style.is_some());
        assert!(tight_decs[0].gutter.is_some());

        // Typst `rgb("#003366")` and `rgb("ff00aa")` each emit ONE swatch square before `rgb(`.
        let typst_src = "#let blue1 = rgb(\"#003366\")\n#let color2 = rgb(\"ff00aa\")\n";
        let typst_matches = extract_universal_colors(typst_src);
        assert_eq!(typst_matches.len(), 2);
        assert_eq!(typst_matches[0].raw, "rgb(\"#003366\")");
        assert_eq!(typst_matches[0].rgba, Rgba8::new(0x00, 0x33, 0x66, 255));
        assert!(typst_matches[0].has_preceding_space);
        assert_eq!(typst_matches[1].raw, "rgb(\"ff00aa\")");
        assert_eq!(typst_matches[1].rgba, Rgba8::new(0xff, 0x00, 0xaa, 255));
        assert!(typst_matches[1].has_preceding_space);
        let typst_decs = build_color_swatch_decorations(typst_src);
        assert_eq!(typst_decs.len(), 2);
        assert!(
            typst_decs
                .iter()
                .all(|d| d.label.is_some() && d.style.is_none())
        );
    }

    #[test]
    fn universal_color_formatter_preserves_typst_and_css_syntaxes() {
        assert_eq!(
            format_universal_color_literal("rgb(\"#003366\")", 0x10, 0xb9, 0x81, 255),
            "rgb(\"#10b981\")"
        );
        assert_eq!(
            format_universal_color_literal("rgb(\"ff00aa\")", 0x10, 0xb9, 0x81, 255),
            "rgb(\"10b981\")"
        );
        assert_eq!(
            format_universal_color_literal("#003366", 0x10, 0xb9, 0x81, 255),
            "#10b981"
        );
        assert_eq!(
            format_universal_color_literal("#003366", 0x10, 0xb9, 0x81, 0x80),
            "#10b98180"
        );
        assert_eq!(
            format_universal_color_literal("rgba(0, 51, 102, 0.50)", 16, 185, 129, 255),
            "rgba(16, 185, 129, 1.00)"
        );
    }

    #[test]
    fn scan_project_palette_deduplicates_across_notations_and_ranks_by_frequency() {
        let files = vec![
            (
                "styles/theme.css".to_owned(),
                "a: #ff0000;\nb: rgb(255, 0, 0);\nc: #00ff00;\n".to_owned(),
            ),
            (
                "src/main.typ".to_owned(),
                "#set text(fill: hsl(0, 100%, 50%))\n#rect(fill: #0000ff)\n".to_owned(),
            ),
        ];

        let palette = scan_project_palette(&files, 10);
        assert_eq!(palette.len(), 3);

        // Red appeared 3 times across hex, rgb(), and hsl().
        assert_eq!(palette[0].hex, "#FF0000");
        assert_eq!(palette[0].count, 3);
        assert_eq!(palette[0].sample_file, "styles/theme.css");
        assert_eq!(palette[0].sample_line_0, 0);
        assert_eq!(palette[0].sample_raw, "#ff0000");

        // Ties (count == 1) sort by ascending hex: #0000FF before #00FF00.
        assert_eq!(palette[1].hex, "#0000FF");
        assert_eq!(palette[1].count, 1);
        assert_eq!(palette[2].hex, "#00FF00");
        assert_eq!(palette[2].count, 1);

        // Respects `max_colors` truncation.
        let top_one = scan_project_palette(&files, 1);
        assert_eq!(top_one.len(), 1);
        assert_eq!(top_one[0].hex, "#FF0000");
    }

    #[test]
    fn inline_swatch_size_scales_with_font_to_match_parentheses_and_brackets() {
        assert_eq!(inline_swatch_size_px(13.0), 13.0);
        assert_eq!(inline_swatch_size_px(16.0), 16.0);
        assert_eq!(inline_swatch_size_px(20.0), 21.0);
        assert_eq!(inline_swatch_size_px(24.0), 25.0);
        assert_eq!(inline_swatch_size_px(8.0), 10.0);
        assert_eq!(inline_swatch_size_px(40.0), 32.0);
        assert_eq!(inline_swatch_size_px(f32::NAN), 13.0);

        let decs_small = build_color_swatch_decorations_for_font("#let c = rgb(\"#003366\")", 13.0);
        let decs_large = build_color_swatch_decorations_for_font("#let c = rgb(\"#003366\")", 20.0);
        assert_eq!(decs_small.len(), 1);
        assert_eq!(decs_large.len(), 1);
        assert!(decs_small[0].label_style.is_some());
        assert!(decs_large[0].label_style.is_some());
        assert_ne!(decs_small[0].label_style, decs_large[0].label_style);
    }
}
