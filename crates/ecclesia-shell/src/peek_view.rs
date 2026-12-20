//! Inline Peek Definition & Peek References overlay (`Alt+F12`), inspired by VS Code.
//!
//! Provides a fast offline symbol-at-cursor extractor and multi-language definition resolver
//! (Rust, Typst, Markdown, Python, JavaScript/TypeScript), an LSP-friendly wrapper
//! ([`build_peek_location_from_source`]) for Tinymist / external LSP results, and a crisp
//! NSH floating peek card ([`peek_definition_view`]) with an optional multi-location sidebar
//! and monospace code viewer highlighting the target definition line.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use ecclesia_ui::controls::{
    ButtonVariant, action_button, close_action_button, keycap, pill_badge,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::AdaptiveColor;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::mini_animate::{MotionMode, modal_enter_motion};

/// Number of context lines included before the target definition line in a peek excerpt.
const EXCERPT_LINES_BEFORE: usize = 3;
/// Number of context lines included after the target definition line in a peek excerpt.
const EXCERPT_LINES_AFTER: usize = 10;

/// A resolved symbol definition or reference location paired with a bounded source excerpt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeekLocation {
    /// Absolute file path on disk, or `None` when the match comes from an unsaved buffer.
    pub file_path: Option<PathBuf>,
    /// Human-readable relative path or filename displayed in the peek header and location list.
    pub display_path: String,
    /// Zero-based line number of the matched definition or reference.
    pub line_0: u32,
    /// Zero-based UTF-16 column offset of the matched symbol on [`Self::line_0`].
    pub col_0: u32,
    /// Short construct kind label (e.g. `"fn"`, `"struct"`, `"let"`, `"label"`, `"heading"`).
    pub kind: String,
    /// Zero-based line number of the first line in [`Self::excerpt_lines`].
    pub excerpt_start_line_0: u32,
    /// Source lines surrounding [`Self::line_0`] (`3` lines before and `10` lines after).
    pub excerpt_lines: Vec<String>,
}

/// Reactive view-model state driving [`peek_definition_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeekDefinitionState {
    /// Whether the inline peek overlay is currently visible.
    pub open: bool,
    /// Symbol identifier being inspected.
    pub symbol: String,
    /// Candidate definition or reference locations.
    pub locations: Vec<PeekLocation>,
    /// Active location index within [`Self::locations`].
    pub selected_idx: usize,
}

impl PeekDefinitionState {
    /// Returns the currently selected location, clamped to [`Self::locations`].
    #[must_use]
    pub fn selected_location(&self) -> Option<&PeekLocation> {
        if self.locations.is_empty() {
            return None;
        }
        let idx = self.selected_idx.min(self.locations.len() - 1);
        self.locations.get(idx)
    }

    /// Returns the clamped index of the active location, if [`Self::locations`] is non-empty.
    #[must_use]
    pub fn clamped_selected_idx(&self) -> Option<usize> {
        if self.locations.is_empty() {
            None
        } else {
            Some(self.selected_idx.min(self.locations.len() - 1))
        }
    }
}

/// User-triggered actions emitted by [`peek_definition_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeekAction {
    /// Highlight a different location from the multi-match sidebar.
    SelectLocation(usize),
    /// Jump to and focus the selected location in the main editor (`F12` or `Enter`).
    OpenInEditor(usize),
    /// Dismiss the inline peek overlay (`Esc` or backdrop click).
    Close,
}

/// Extracts the identifier at `(line_0, col_u16)` from `source`.
///
/// Supports `_` for code identifiers and `-` for Typst/Markdown labels and kebab-case names,
/// and automatically strips leading `@` or `#` sigils (Typst citations and function calls).
#[must_use]
pub fn extract_symbol_at_cursor(source: &str, line_0: u32, col_u16: u32) -> Option<String> {
    let line = split_lines_preserving_empty(source)
        .get(line_0 as usize)
        .copied()?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }

    // Map UTF-16 column offset to a character index in `chars`.
    let mut utf16_acc: u32 = 0;
    let mut cursor_idx = chars.len();
    for (idx, ch) in chars.iter().enumerate() {
        let width = u32::try_from(ch.len_utf16()).unwrap_or(1);
        if col_u16 < utf16_acc.saturating_add(width) {
            cursor_idx = idx;
            break;
        }
        utf16_acc = utf16_acc.saturating_add(width);
    }

    // Locate an anchor character inside a symbol around `cursor_idx`.
    let anchor = if cursor_idx < chars.len() && is_symbol_char(chars[cursor_idx]) {
        Some(cursor_idx)
    } else if cursor_idx < chars.len()
        && matches!(chars[cursor_idx], '@' | '#' | '<')
        && cursor_idx + 1 < chars.len()
        && is_symbol_char(chars[cursor_idx + 1])
    {
        Some(cursor_idx + 1)
    } else if cursor_idx > 0 && is_symbol_char(chars[cursor_idx - 1]) {
        Some(cursor_idx - 1)
    } else {
        None
    }?;

    let mut start = anchor;
    while start > 0 && is_symbol_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < chars.len() && is_symbol_char(chars[end]) {
        end += 1;
    }

    let raw: String = chars[start..end].iter().collect();
    let cleaned = raw.trim_start_matches(['@', '#']).trim_matches('-');

    if cleaned.is_empty() || !cleaned.chars().any(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }

    Some(cleaned.to_owned())
}

/// Wraps a known file location and full source text into a [`PeekLocation`] with a bounded
/// source excerpt (`3` lines before and `10` lines after `line_0`).
///
/// Designed for wrapping both offline matches and Tinymist / external LSP `textDocument/definition`
/// responses into the same [`PeekLocation`] representation.
#[must_use]
pub fn build_peek_location_from_source(
    file_path: Option<PathBuf>,
    display_path: String,
    source: &str,
    line_0: u32,
    col_0: u32,
    kind: impl Into<String>,
) -> PeekLocation {
    let lines = split_lines_preserving_empty(source);
    let (excerpt_start_line_0, excerpt_lines) = if lines.is_empty() {
        (0, Vec::new())
    } else {
        let last_idx = lines.len() - 1;
        let target_idx = (line_0 as usize).min(last_idx);
        let start_idx = target_idx.saturating_sub(EXCERPT_LINES_BEFORE);
        let end_idx = target_idx.saturating_add(EXCERPT_LINES_AFTER).min(last_idx);
        let excerpt = lines[start_idx..=end_idx]
            .iter()
            .map(|line| (*line).to_owned())
            .collect();
        (u32::try_from(start_idx).unwrap_or(u32::MAX), excerpt)
    };

    PeekLocation {
        file_path,
        display_path,
        line_0,
        col_0,
        kind: kind.into(),
        excerpt_start_line_0,
        excerpt_lines,
    }
}

/// Resolves offline symbol definitions across the active document and workspace files.
///
/// Scans `active_source` first, followed by `workspace_files` (skipping any entry whose path
/// equals `active_path`), and caps the result list at `max_results`.
///
/// Supported definition forms:
/// - **Rust:** `fn`, `struct`, `enum`, `trait`, `type`, `const`, `static`, `mod`, `macro_rules!`
/// - **Typst:** `#let`, `let`, `<label>` labels, and `=` headings containing `symbol`
/// - **Markdown:** ATX headings (`# ...`) and reference link definitions (`[symbol]:`)
/// - **Python:** `def`, `async def`, `class`
/// - **JS/TS:** `function`, `class`, `interface`, `type`, `const <sym> =`, `export const <sym>`
#[must_use]
pub fn resolve_symbol_definitions(
    symbol: &str,
    active_path: Option<&Path>,
    active_display: &str,
    active_source: &str,
    workspace_files: &[(PathBuf, String, String)],
    max_results: usize,
) -> Vec<PeekLocation> {
    let sym = symbol.trim().trim_start_matches(['@', '#']);
    if sym.is_empty() || max_results == 0 {
        return Vec::new();
    }

    let mut results = Vec::new();
    scan_source_for_definitions(
        sym,
        active_path.map(Path::to_path_buf),
        active_display,
        active_source,
        max_results,
        &mut results,
    );

    for (path, display, content) in workspace_files {
        if results.len() >= max_results {
            break;
        }
        if active_path.is_some_and(|active| active == path.as_path()) {
            continue;
        }
        scan_source_for_definitions(
            sym,
            Some(path.clone()),
            display,
            content,
            max_results,
            &mut results,
        );
    }

    results
}

/// Renders the inline VS Code-style Peek Definition floating card (`820 × 340 px`).
///
/// Keyboard shortcuts active while mounted:
/// - `↑` / `↓`: cycle between candidate locations when multiple matches exist.
/// - `F12` / `Enter`: jump to the active location in the main editor.
/// - `Esc` (or clicking the backdrop): dismiss the peek overlay.
pub(crate) fn peek_definition_view(
    state: Signal<PeekDefinitionState>,
    on_action: impl Fn(PeekAction) + Copy + 'static,
) -> impl IntoElement {
    let nav_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    let single_opts = KeyOptions {
        repeat: false,
        ..nav_opts
    };

    on_key_with("escape", single_opts, move |_| on_action(PeekAction::Close));
    on_key_with("f12", single_opts, move |_| {
        if let Some(idx) = state.with_untracked(PeekDefinitionState::clamped_selected_idx) {
            on_action(PeekAction::OpenInEditor(idx));
        }
    });
    on_key_with("enter", single_opts, move |_| {
        if let Some(idx) = state.with_untracked(PeekDefinitionState::clamped_selected_idx) {
            on_action(PeekAction::OpenInEditor(idx));
        }
    });
    on_key_with("down", nav_opts, move |_| {
        let next = state.with_untracked(|s| {
            if s.locations.len() <= 1 {
                None
            } else {
                Some((s.selected_idx + 1) % s.locations.len())
            }
        });
        if let Some(idx) = next {
            on_action(PeekAction::SelectLocation(idx));
        }
    });
    on_key_with("up", nav_opts, move |_| {
        let prev = state.with_untracked(|s| {
            if s.locations.len() <= 1 {
                None
            } else {
                Some(
                    s.selected_idx
                        .min(s.locations.len() - 1)
                        .checked_sub(1)
                        .unwrap_or(s.locations.len() - 1),
                )
            }
        });
        if let Some(idx) = prev {
            on_action(PeekAction::SelectLocation(idx));
        }
    });

    let modal_motion = modal_enter_motion(MotionMode::resolve(true, false, reduce_motion()));

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.28))
        .items_center()
        .justify_center()
        .child(
            button()
                .accessibility_label("Dismiss Peek Definition Overlay")
                .on_press(move || on_action(PeekAction::Close))
                .absolute()
                .inset_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("peek-definition-overlay")
                .w(px(820.0))
                .h(px(340.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                .overflow_hidden()
                // 1. Header Bar
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Code, 14.0))
                        .child(
                            view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                text(move || {
                                    state.with(|s| {
                                        if s.symbol.is_empty() {
                                            "Peek Definition".to_owned()
                                        } else {
                                            format!("Peek Definition: {}", s.symbol)
                                        }
                                    })
                                })
                                .text_xs()
                                .number_of_lines(1)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                            ),
                        )
                        .child(pill_badge(move || {
                            state.with(|s| match s.clamped_selected_idx() {
                                Some(idx) => format!("{} / {}", idx + 1, s.locations.len()),
                                None => "0 / 0".to_owned(),
                            })
                        }))
                        .child(when(
                            move || state.with(|s| !s.locations.is_empty()),
                            move || {
                                action_button(
                                    "Open in Editor (F12)",
                                    ButtonVariant::Primary,
                                    move || {
                                        if let Some(idx) = state.with_untracked(
                                            PeekDefinitionState::clamped_selected_idx,
                                        ) {
                                            on_action(PeekAction::OpenInEditor(idx));
                                        }
                                    },
                                )
                            },
                        ))
                        .child(close_action_button(
                            "Close",
                            "Close Peek Definition (Esc)",
                            move || on_action(PeekAction::Close),
                        )),
                )
                // 2. Main Body: Optional Left Locations List + Right Code Viewer
                .child(
                    view()
                        .flex_row()
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_hidden()
                        .child(when(
                            move || state.with(|s| s.locations.len() > 1),
                            move || peek_locations_sidebar(state, on_action),
                        ))
                        .child(peek_code_viewer(state)),
                )
                // 3. Footer Hint Bar
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(5.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(keycap("F12"))
                        .child(footer_label("Open in Editor"))
                        .child(footer_sep())
                        .child(keycap("↑/↓"))
                        .child(footer_label("Switch Location"))
                        .child(footer_sep())
                        .child(keycap("Esc"))
                        .child(footer_label("Close"))
                        .child(view().flex_1())
                        .child(
                            view()
                                .min_w(px(0.0))
                                .max_w(px(300.0))
                                .overflow_hidden()
                                .child(
                                    text(move || {
                                        state.with(|s| {
                                            s.selected_location().map_or_else(String::new, |loc| {
                                                format!(
                                                    "{}:{}:{}",
                                                    loc.display_path,
                                                    loc.line_0 + 1,
                                                    loc.col_0 + 1
                                                )
                                            })
                                        })
                                    })
                                    .text_xs()
                                    .number_of_lines(1)
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().muted_foreground),
                                ),
                        ),
                ),
        )
}

/// Renders the optional left location selector sidebar shown when `locations.len() > 1`.
fn peek_locations_sidebar(
    state: Signal<PeekDefinitionState>,
    on_action: impl Fn(PeekAction) + Copy + 'static,
) -> impl IntoElement {
    scroll()
        .smooth_wheel(true)
        .w(px(230.0))
        .h_full()
        .flex_shrink(0.0)
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().border)
        .child(view().flex_col().p_2().gap_1().child(each(
            move || {
                state.with(|s| {
                    s.locations
                        .iter()
                        .cloned()
                        .enumerate()
                        .collect::<Vec<(usize, PeekLocation)>>()
                })
            },
            |(idx, loc)| {
                format!(
                    "{idx}:{}:{}:{}:{}",
                    loc.display_path, loc.line_0, loc.col_0, loc.kind
                )
            },
            move |row_sig, _| {
                let (idx, loc) = row_sig.get_untracked();
                let line_badge = format!("Ln {}", loc.line_0 + 1);
                let kind_label = loc.kind.clone();
                let display_path = loc.display_path.clone();
                let row_a11y = format!(
                    "Select {} at {}:{}",
                    kind_label,
                    display_path,
                    loc.line_0 + 1
                );

                button()
                    .accessibility_label(row_a11y)
                    .selected(move || state.with(|s| s.clamped_selected_idx() == Some(idx)))
                    .on_press(move || on_action(PeekAction::SelectLocation(idx)))
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(move || {
                        if state.with(|s| s.clamped_selected_idx() == Some(idx)) {
                            theme().primary
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .flex_col()
                    .items_start()
                    .gap(px(2.0))
                    .hover(|s| s.bg(move || theme().accent))
                    .selected_style(|s| s.bg(move || theme().secondary))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                    text(display_path)
                                        .text_xs()
                                        .number_of_lines(1)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                ),
                            )
                            .child(pill_badge(kind_label)),
                    )
                    .child(
                        text(line_badge)
                            .text_size(px(11.0))
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        )))
}

/// Renders the right-hand monospace code viewer with line numbers and an accented highlight band.
fn peek_code_viewer(state: Signal<PeekDefinitionState>) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .flex_col()
        .bg(move || theme().background)
        .overflow_hidden()
        .child(when(
            move || state.with(|s| s.selected_location().is_some()),
            move || {
                view()
                    .px(px(10.0))
                    .py(px(5.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(move || theme().secondary)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(icon_view(Icon::FileText, 12.0))
                    .child(
                        view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                            text(move || {
                                state.with(|s| {
                                    s.selected_location()
                                        .map(|l| l.display_path.clone())
                                        .unwrap_or_default()
                                })
                            })
                            .text_xs()
                            .number_of_lines(1)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                        ),
                    )
                    .child(pill_badge(move || {
                        state.with(|s| {
                            s.selected_location()
                                .map(|l| l.kind.clone())
                                .unwrap_or_default()
                        })
                    }))
                    .child(pill_badge(move || {
                        state.with(|s| {
                            s.selected_location()
                                .map(|l| format!("Ln {}", l.line_0 + 1))
                                .unwrap_or_default()
                        })
                    }))
            },
        ))
        .child(
            scroll().smooth_wheel(true).flex_1().child(
                view()
                    .flex_col()
                    .py(px(6.0))
                    .child(when(
                        move || state.with(|s| s.locations.is_empty()),
                        move || {
                            view().p_3().child(
                                text(move || {
                                    state.with(|s| {
                                        if s.symbol.is_empty() {
                                            "No symbol selected to peek.".to_owned()
                                        } else {
                                            format!("No definition found for \"{}\".", s.symbol)
                                        }
                                    })
                                })
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                            )
                        },
                    ))
                    .child(each(
                        move || {
                            state.with(|s| {
                                let Some(loc) = s.selected_location() else {
                                    return Vec::new();
                                };
                                let target_line_0 = loc.line_0;
                                let start_line_0 = loc.excerpt_start_line_0;
                                let path_key = loc.display_path.clone();
                                loc.excerpt_lines
                                    .iter()
                                    .enumerate()
                                    .map(|(offset, content)| {
                                        let line_0 = start_line_0
                                            .saturating_add(u32::try_from(offset).unwrap_or(0));
                                        (
                                            path_key.clone(),
                                            line_0 + 1,
                                            content.clone(),
                                            line_0 == target_line_0,
                                        )
                                    })
                                    .collect::<Vec<(String, u32, String, bool)>>()
                            })
                        },
                        |(path_key, line_1, content, is_hl)| {
                            format!("{path_key}:{line_1}:{}:{content}", u8::from(*is_hl))
                        },
                        move |line_sig, _| {
                            let (_, line_1, content, is_target) = line_sig.get_untracked();
                            let line_num_str = format!("{line_1:>4}");
                            view()
                                .w_full()
                                .px(px(8.0))
                                .py(px(1.5))
                                .flex_row()
                                .items_start()
                                .gap_2()
                                .border_l_1()
                                .border_color(move || {
                                    if is_target {
                                        theme().primary
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .bg(move || {
                                    if is_target {
                                        theme().primary.opacity(0.16)
                                    } else {
                                        theme().background
                                    }
                                })
                                .child(
                                    view().w(px(38.0)).flex_shrink(0.0).child(
                                        text(line_num_str)
                                            .text_size(px(11.0))
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .font_weight(if is_target {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(move || {
                                                if is_target {
                                                    theme().primary
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    ),
                                )
                                .child(
                                    view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                        text(content)
                                            .text_xs()
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .text_color(move || theme().foreground),
                                    ),
                                )
                        },
                    )),
            ),
        )
}

fn footer_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

fn footer_sep() -> impl IntoElement {
    text("|")
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

/// Source language classification inferred from file extension for high-precision matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceLanguage {
    Rust,
    Typst,
    Markdown,
    Python,
    JsTs,
    Unknown,
}

fn detect_source_language(file_path: Option<&Path>, display_path: &str) -> SourceLanguage {
    let ext = file_path
        .and_then(Path::extension)
        .or_else(|| Path::new(display_path).extension())
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);

    match ext.as_deref() {
        Some("rs") => SourceLanguage::Rust,
        Some("typ") => SourceLanguage::Typst,
        Some("md" | "markdown" | "mdx") => SourceLanguage::Markdown,
        Some("py" | "pyi") => SourceLanguage::Python,
        Some("js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts") => SourceLanguage::JsTs,
        _ => SourceLanguage::Unknown,
    }
}

fn scan_source_for_definitions(
    symbol: &str,
    file_path: Option<PathBuf>,
    display_path: &str,
    source: &str,
    max_results: usize,
    out: &mut Vec<PeekLocation>,
) {
    if out.len() >= max_results {
        return;
    }

    let lang = detect_source_language(file_path.as_deref(), display_path);
    let lines = split_lines_preserving_empty(source);

    for (idx, line) in lines.iter().enumerate() {
        if out.len() >= max_results {
            break;
        }
        let Some((kind, byte_col)) = match_definition_line(lang, line, symbol) else {
            continue;
        };
        let line_0 = u32::try_from(idx).unwrap_or(u32::MAX);
        let col_0 = byte_offset_to_utf16_col(line, byte_col);
        out.push(build_peek_location_from_source(
            file_path.clone(),
            display_path.to_owned(),
            source,
            line_0,
            col_0,
            kind,
        ));
    }
}

fn match_definition_line(
    lang: SourceLanguage,
    line: &str,
    symbol: &str,
) -> Option<(&'static str, usize)> {
    match lang {
        SourceLanguage::Rust => match_rust_definition(line, symbol),
        SourceLanguage::Typst => match_typst_definition(line, symbol),
        SourceLanguage::Markdown => match_markdown_definition(line, symbol),
        SourceLanguage::Python => match_python_definition(line, symbol),
        SourceLanguage::JsTs => match_jsts_definition(line, symbol),
        SourceLanguage::Unknown => match_rust_definition(line, symbol)
            .or_else(|| match_typst_definition(line, symbol))
            .or_else(|| match_python_definition(line, symbol))
            .or_else(|| match_jsts_definition(line, symbol))
            .or_else(|| match_markdown_definition(line, symbol)),
    }
}

fn match_rust_definition(line: &str, symbol: &str) -> Option<(&'static str, usize)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
    {
        return None;
    }

    let leading_ws = line.len() - trimmed.len();
    let (rest, offset) = strip_rust_modifiers(trimmed);
    let base = leading_ws + offset;

    if let Some(col) = match_keyword_ident(rest, "macro_rules!", symbol, is_code_ident_char) {
        return Some(("macro", base + col));
    }

    let keywords = [
        ("fn", "fn"),
        ("struct", "struct"),
        ("enum", "enum"),
        ("trait", "trait"),
        ("type", "type"),
        ("const", "const"),
        ("static", "static"),
        ("mod", "mod"),
    ];

    for (kw, kind) in keywords {
        if let Some(col) = match_keyword_ident(rest, kw, symbol, is_code_ident_char) {
            return Some((kind, base + col));
        }
        if kw == "static"
            && let Some(after_static) = strip_keyword_prefix(rest, "static")
            && let Some(col) = match_keyword_ident(after_static, "mut", symbol, is_code_ident_char)
        {
            let static_delta = rest.len() - after_static.len();
            return Some(("static", base + static_delta + col));
        }
    }

    None
}

fn strip_rust_modifiers(mut s: &str) -> (&str, usize) {
    let orig_len = s.len();
    loop {
        if let Some(after_pub) = s.strip_prefix("pub") {
            if let Some(paren_rest) = after_pub.strip_prefix('(')
                && let Some(close_idx) = paren_rest.find(')')
            {
                s = paren_rest[close_idx + 1..].trim_start();
                continue;
            }
            if after_pub.starts_with(char::is_whitespace) {
                s = after_pub.trim_start();
                continue;
            }
        }
        if let Some(after_extern) = strip_keyword_prefix(s, "extern") {
            let trimmed_abi = if let Some(quoted) = after_extern.strip_prefix('"')
                && let Some(end_quote) = quoted.find('"')
            {
                quoted[end_quote + 1..].trim_start()
            } else {
                after_extern
            };
            s = trimmed_abi;
            continue;
        }
        if let Some(next) = strip_keyword_prefix(s, "async")
            .or_else(|| strip_keyword_prefix(s, "unsafe"))
            .or_else(|| strip_keyword_prefix(s, "default"))
        {
            s = next;
            continue;
        }
        // Only strip `const` as a modifier when followed by `fn` or `unsafe`.
        if let Some(after_const) = strip_keyword_prefix(s, "const")
            && (strip_keyword_prefix(after_const, "fn").is_some()
                || strip_keyword_prefix(after_const, "unsafe").is_some())
        {
            s = after_const;
            continue;
        }
        break;
    }
    (s, orig_len - s.len())
}

fn match_typst_definition(line: &str, symbol: &str) -> Option<(&'static str, usize)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return None;
    }
    let leading_ws = line.len() - trimmed.len();

    // `#let <sym>` or `let <sym>`
    if let Some(after_hash) = trimmed.strip_prefix('#')
        && let Some(col) = match_keyword_ident(after_hash, "let", symbol, is_symbol_char)
    {
        return Some(("let", leading_ws + 1 + col));
    }
    if let Some(col) = match_keyword_ident(trimmed, "let", symbol, is_symbol_char) {
        return Some(("let", leading_ws + col));
    }

    // Typst label `<sym>` anywhere on the line (ignoring escaped `\<sym>`).
    let label_needle = format!("<{symbol}>");
    let mut search_from = 0;
    while let Some(rel_idx) = line[search_from..].find(&label_needle) {
        let abs_idx = search_from + rel_idx;
        let escaped = abs_idx > 0 && line.as_bytes()[abs_idx - 1] == b'\\';
        if !escaped {
            return Some(("label", abs_idx + 1));
        }
        search_from = abs_idx + label_needle.len();
    }

    // Typst heading (`= ...`, `== ...`) containing `<sym>`.
    let eq_count = trimmed.bytes().take_while(|b| *b == b'=').count();
    if eq_count > 0 {
        let after_eq = &trimmed[eq_count..];
        if after_eq.starts_with(char::is_whitespace)
            && let Some(rel_col) = find_word_token(after_eq, symbol)
        {
            return Some(("heading", leading_ws + eq_count + rel_col));
        }
    }

    None
}

fn match_markdown_definition(line: &str, symbol: &str) -> Option<(&'static str, usize)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    let leading_ws = line.len() - trimmed.len();

    // Reference link definition: `[<sym>]: ...`
    if let Some(after_open) = trimmed.strip_prefix('[')
        && let Some(close_idx) = after_open.find("]:")
    {
        let label = &after_open[..close_idx];
        if label.eq_ignore_ascii_case(symbol) {
            return Some(("ref-link", leading_ws + 1));
        }
    }

    // ATX heading: `# ... <sym>` (1..=6 `#` followed by space/tab).
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) {
        let after_hashes = &trimmed[hashes..];
        if after_hashes.starts_with(char::is_whitespace) {
            if let Some(rel_col) = find_word_token(after_hashes, symbol) {
                return Some(("heading", leading_ws + hashes + rel_col));
            }
            if slugify_heading(after_hashes) == symbol.to_ascii_lowercase() {
                let text_start = after_hashes.len() - after_hashes.trim_start().len();
                return Some(("heading", leading_ws + hashes + text_start));
            }
        }
    }

    None
}

fn match_python_definition(line: &str, symbol: &str) -> Option<(&'static str, usize)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let leading_ws = line.len() - trimmed.len();

    if let Some(after_async) = strip_keyword_prefix(trimmed, "async")
        && let Some(col) = match_keyword_ident(after_async, "def", symbol, is_code_ident_char)
    {
        let async_delta = trimmed.len() - after_async.len();
        return Some(("async def", leading_ws + async_delta + col));
    }
    if let Some(col) = match_keyword_ident(trimmed, "def", symbol, is_code_ident_char) {
        return Some(("def", leading_ws + col));
    }
    if let Some(col) = match_keyword_ident(trimmed, "class", symbol, is_code_ident_char) {
        return Some(("class", leading_ws + col));
    }

    None
}

fn match_jsts_definition(line: &str, symbol: &str) -> Option<(&'static str, usize)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
    {
        return None;
    }
    let leading_ws = line.len() - trimmed.len();
    let (rest, offset, had_export) = strip_jsts_modifiers(trimmed);
    let base = leading_ws + offset;

    if let Some(after_fn) = strip_keyword_prefix(rest, "function") {
        let after_star = after_fn.strip_prefix('*').map_or(after_fn, str::trim_start);
        if is_exact_ident_at_start(after_star, symbol, is_js_ident_char) {
            let delta = rest.len() - after_star.len();
            return Some(("function", base + delta));
        }
    }
    if let Some(col) = match_keyword_ident(rest, "class", symbol, is_js_ident_char) {
        return Some(("class", base + col));
    }
    if let Some(col) = match_keyword_ident(rest, "interface", symbol, is_js_ident_char) {
        return Some(("interface", base + col));
    }
    if let Some(col) = match_keyword_ident(rest, "type", symbol, is_js_ident_char) {
        return Some(("type", base + col));
    }
    if let Some(col) = match_keyword_ident(rest, "const", symbol, is_js_ident_char) {
        let after_sym = rest[col + symbol.len()..].trim_start();
        if had_export || after_sym.starts_with('=') || after_sym.starts_with(':') {
            return Some(("const", base + col));
        }
    }

    None
}

fn strip_jsts_modifiers(mut s: &str) -> (&str, usize, bool) {
    let orig_len = s.len();
    let mut had_export = false;
    loop {
        if let Some(next) = strip_keyword_prefix(s, "export") {
            had_export = true;
            s = next;
            continue;
        }
        if let Some(next) = strip_keyword_prefix(s, "default")
            .or_else(|| strip_keyword_prefix(s, "declare"))
            .or_else(|| strip_keyword_prefix(s, "async"))
            .or_else(|| strip_keyword_prefix(s, "abstract"))
        {
            s = next;
            continue;
        }
        break;
    }
    (s, orig_len - s.len(), had_export)
}

fn strip_keyword_prefix<'a>(input: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(keyword)?;
    if rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn match_keyword_ident(
    input: &str,
    keyword: &str,
    symbol: &str,
    ident_pred: fn(char) -> bool,
) -> Option<usize> {
    let after_kw = strip_keyword_prefix(input, keyword)?;
    if is_exact_ident_at_start(after_kw, symbol, ident_pred) {
        Some(input.len() - after_kw.len())
    } else {
        None
    }
}

fn is_exact_ident_at_start(input: &str, symbol: &str, ident_pred: fn(char) -> bool) -> bool {
    let Some(after_sym) = input.strip_prefix(symbol) else {
        return false;
    };
    after_sym.chars().next().is_none_or(|ch| !ident_pred(ch))
}

fn find_word_token(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    // Prefer exact case match first, then fall back to ASCII case-insensitive token match.
    if let Some(pos) = find_word_token_exact(haystack, needle) {
        return Some(pos);
    }
    let hay_lower = haystack.to_ascii_lowercase();
    let needle_lower = needle.to_ascii_lowercase();
    if hay_lower.len() == haystack.len() {
        find_word_token_exact(&hay_lower, &needle_lower)
    } else {
        None
    }
}

fn find_word_token_exact(haystack: &str, needle: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(needle) {
        let start = from + rel;
        let end = start + needle.len();
        let left_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_symbol_char(c));
        let right_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !is_symbol_char(c));
        if left_ok && right_ok {
            return Some(start);
        }
        from = start + 1;
        while from < haystack.len() && !haystack.is_char_boundary(from) {
            from += 1;
        }
    }
    None
}

fn slugify_heading(heading: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in heading.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn split_lines_preserving_empty(source: &str) -> Vec<&str> {
    if source.is_empty() {
        return Vec::new();
    }
    source
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

fn byte_offset_to_utf16_col(line: &str, byte_offset: usize) -> u32 {
    let clamped = byte_offset.min(line.len());
    let mut utf16_col: u32 = 0;
    for (idx, ch) in line.char_indices() {
        if idx >= clamped {
            break;
        }
        utf16_col = utf16_col.saturating_add(u32::try_from(ch.len_utf16()).unwrap_or(1));
    }
    utf16_col
}

fn is_symbol_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

fn is_code_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_js_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_symbol_at_cursor_handles_code_typst_and_markdown_identifiers() {
        let src = "fn compute_score(x: i32) {\n    #render-card(@sec-intro)\n    <fig-arch>\n}";

        assert_eq!(
            extract_symbol_at_cursor(src, 0, 5),
            Some("compute_score".to_owned())
        );
        // Cursor right on `#` before a Typst kebab-case call strips `#`.
        assert_eq!(
            extract_symbol_at_cursor(src, 1, 4),
            Some("render-card".to_owned())
        );
        // Cursor on `@` before a Typst citation strips `@`.
        assert_eq!(
            extract_symbol_at_cursor(src, 1, 17),
            Some("sec-intro".to_owned())
        );
        // Cursor inside `<fig-arch>` extracts `fig-arch`.
        assert_eq!(
            extract_symbol_at_cursor(src, 2, 6),
            Some("fig-arch".to_owned())
        );
        // Out-of-bounds line returns `None`.
        assert_eq!(extract_symbol_at_cursor(src, 99, 0), None);
    }

    #[test]
    fn resolve_rust_fn_struct_and_trait_definitions() {
        let rust_src = "\
pub struct RenderEngine {
    width: u32,
}

pub trait LayoutPass {
    fn run(&self);
}

pub async fn compute_layout(engine: &RenderEngine) -> usize {
    let _ = engine;
    42
}
";
        let path = PathBuf::from("src/render.rs");

        let fn_hits = resolve_symbol_definitions(
            "compute_layout",
            Some(&path),
            "src/render.rs",
            rust_src,
            &[],
            10,
        );
        assert_eq!(fn_hits.len(), 1);
        assert_eq!(fn_hits[0].kind, "fn");
        assert_eq!(fn_hits[0].line_0, 8);
        assert_eq!(fn_hits[0].col_0, 13);

        let struct_hits = resolve_symbol_definitions(
            "RenderEngine",
            Some(&path),
            "src/render.rs",
            rust_src,
            &[],
            10,
        );
        assert_eq!(struct_hits.len(), 1);
        assert_eq!(struct_hits[0].kind, "struct");
        assert_eq!(struct_hits[0].line_0, 0);

        let trait_hits = resolve_symbol_definitions(
            "LayoutPass",
            Some(&path),
            "src/render.rs",
            rust_src,
            &[],
            10,
        );
        assert_eq!(trait_hits.len(), 1);
        assert_eq!(trait_hits[0].kind, "trait");
        assert_eq!(trait_hits[0].line_0, 4);
    }

    #[test]
    fn resolve_typst_let_label_and_heading_definitions() {
        let typst_src = "\
#let accent-box(body) = rect(body)

= Methodology <sec-methods>

#accent-box[See @sec-methods]
";
        let path = PathBuf::from("paper.typ");

        let let_hits =
            resolve_symbol_definitions("#accent-box", Some(&path), "paper.typ", typst_src, &[], 10);
        assert_eq!(let_hits.len(), 1);
        assert_eq!(let_hits[0].kind, "let");
        assert_eq!(let_hits[0].line_0, 0);

        let label_hits = resolve_symbol_definitions(
            "@sec-methods",
            Some(&path),
            "paper.typ",
            typst_src,
            &[],
            10,
        );
        assert_eq!(label_hits.len(), 1);
        assert_eq!(label_hits[0].kind, "label");
        assert_eq!(label_hits[0].line_0, 2);

        let heading_hits =
            resolve_symbol_definitions("Methodology", Some(&path), "paper.typ", typst_src, &[], 10);
        assert_eq!(heading_hits.len(), 1);
        assert_eq!(heading_hits[0].kind, "heading");
        assert_eq!(heading_hits[0].line_0, 2);
    }

    #[test]
    fn resolve_python_and_jsts_and_markdown_definitions() {
        let py_file = (
            PathBuf::from("app.py"),
            "app.py".to_owned(),
            "class Pipeline:\n    pass\n\nasync def fetch_records(limit):\n    return []\n"
                .to_owned(),
        );
        let ts_file = (
            PathBuf::from("ui.ts"),
            "ui.ts".to_owned(),
            "export interface EditorConfig {\n  tabSize: number;\n}\nexport function mountView() {}\nexport const DEFAULT_ZOOM = 100;\n"
                .to_owned(),
        );
        let md_file = (
            PathBuf::from("README.md"),
            "README.md".to_owned(),
            "# Architecture\n\n[spec-link]: https://example.org/spec\n".to_owned(),
        );
        let ws = vec![py_file, ts_file, md_file];

        let py_cls = resolve_symbol_definitions("Pipeline", None, "scratch.txt", "", &ws, 10);
        assert_eq!(py_cls.len(), 1);
        assert_eq!(py_cls[0].kind, "class");

        let py_fn = resolve_symbol_definitions("fetch_records", None, "scratch.txt", "", &ws, 10);
        assert_eq!(py_fn.len(), 1);
        assert_eq!(py_fn[0].kind, "async def");

        let ts_iface = resolve_symbol_definitions("EditorConfig", None, "scratch.txt", "", &ws, 10);
        assert_eq!(ts_iface.len(), 1);
        assert_eq!(ts_iface[0].kind, "interface");

        let ts_fn = resolve_symbol_definitions("mountView", None, "scratch.txt", "", &ws, 10);
        assert_eq!(ts_fn.len(), 1);
        assert_eq!(ts_fn[0].kind, "function");

        let ts_const = resolve_symbol_definitions("DEFAULT_ZOOM", None, "scratch.txt", "", &ws, 10);
        assert_eq!(ts_const.len(), 1);
        assert_eq!(ts_const[0].kind, "const");

        let md_ref = resolve_symbol_definitions("spec-link", None, "scratch.txt", "", &ws, 10);
        assert_eq!(md_ref.len(), 1);
        assert_eq!(md_ref[0].kind, "ref-link");
    }

    #[test]
    fn excerpt_bounds_clamp_cleanly_at_start_middle_and_end() {
        let lines: Vec<String> = (0..30).map(|i| format!("line_{i}")).collect();
        let src = lines.join("\n");

        // Near start (line 1): 1 line before + target + 10 lines after = 12 lines (0..=11).
        let start_loc = build_peek_location_from_source(None, "a.rs".to_owned(), &src, 1, 0, "fn");
        assert_eq!(start_loc.excerpt_start_line_0, 0);
        assert_eq!(start_loc.excerpt_lines.len(), 12);
        assert_eq!(start_loc.excerpt_lines[0], "line_0");
        assert_eq!(start_loc.excerpt_lines[11], "line_11");

        // Middle (line 10): 3 before (7..=9) + target (10) + 10 after (11..=20) = 14 lines.
        let mid_loc = build_peek_location_from_source(None, "a.rs".to_owned(), &src, 10, 2, "fn");
        assert_eq!(mid_loc.excerpt_start_line_0, 7);
        assert_eq!(mid_loc.excerpt_lines.len(), 14);
        assert_eq!(mid_loc.excerpt_lines[0], "line_7");
        assert_eq!(mid_loc.excerpt_lines[13], "line_20");

        // Near end (line 28): 3 before (25..=27) + target (28) + 1 after (29) = 5 lines.
        let end_loc = build_peek_location_from_source(None, "a.rs".to_owned(), &src, 28, 0, "fn");
        assert_eq!(end_loc.excerpt_start_line_0, 25);
        assert_eq!(end_loc.excerpt_lines.len(), 5);
        assert_eq!(end_loc.excerpt_lines[0], "line_25");
        assert_eq!(end_loc.excerpt_lines[4], "line_29");
    }
}
