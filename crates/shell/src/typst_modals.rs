//! Interactive Typst & Tinymist floating overlays, modals, and inline asset previewer.
//!
//! Provides six theme-styled NSH components matching `settings_ui.rs` and `typst_assist.rs`:
//! - [`export_modal_view`]: Interactive Export Modal (`PDF 1.7` .. `PDFPC`, page range, custom PNG
//!   PPI `72..=600`, transparent background, merged single image, PDF accessibility tagging).
//! - [`matrix_modal_view`]: Interactive `Rows × Cols` (`1..=12`) Typst `mat(...)` generator with
//!   `2×2`, `3×3`, `4×4` presets and live preview.
//! - [`hover_periscope_card`]: Floating `(x, y)`-anchored hover card displaying Tinymist Periscope
//!   live rendered SVG previews, clean documentation text, and optional color swatch previews.
//! - [`code_actions_popover`]: Floating `Mod+.` quick-fix & refactor popover anchored near the
//!   caret with keyboard Up/Down/Enter/Esc navigation and one-click apply.
//! - [`review_comment_composer_modal`]: Compact modal for composing a new inline review comment or
//!   threaded reply anchored to the active editor selection.
//! - [`asset_preview_pane`]: Clean inline visual previewer for opened image assets
//!   (`.png`/`.jpg`/`.svg`/`.gif`/`.webp`) and font files (`.ttf`/`.otf`/`.ttc`/`.woff`/`.woff2`)
//!   with pixel/point metadata and a 4-tier `12pt` / `18pt` / `28pt` / `42pt` font specimen
//!   waterfall.

use std::fs;
use std::path::{Path, PathBuf};

use ecclesia_typst::{
    ExportFormat, ExportOptions, LspCodeAction, LspColorInfo, LspHoverInfo, LspSignatureHelp,
    generate_typst_matrix_snippet, read_png_dimensions, read_svg_dimensions_pt,
};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, action_button_disabled, bar_tooltip, close_action_button,
    close_x_button, keycap, pill_badge,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_tinted};
use ecclesia_ui::theme::{DEFAULT_CODE_FONT_STACK, DEFAULT_MATH_FONT_STACK};
use nsh_base::{button, input, theme};
use nsh_core::color::Rgba;
use nsh_core::element::{AdaptiveColor, BorderCurve};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::typst_studio::TypstExportAction;

/// Minimum allowed custom PNG export PPI in the Interactive Export Modal.
pub const MIN_EXPORT_PPI: u32 = 72;

/// Maximum allowed custom PNG export PPI in the Interactive Export Modal.
pub const MAX_EXPORT_PPI: u32 = 600;

/// Minimum matrix dimension in [`matrix_modal_view`].
pub const MIN_MATRIX_DIM: usize = 1;

/// Maximum matrix dimension in [`matrix_modal_view`].
pub const MAX_MATRIX_DIM: usize = 12;

/// Quick PNG PPI presets offered in [`export_modal_view`].
const PNG_PPI_PRESETS: [u32; 4] = [72, 144, 300, 600];

/// Waterfall specimen point sizes rendered by [`asset_preview_pane`] for font files.
const FONT_WATERFALL_SIZES: [(u32, f32); 4] = [(12, 12.0), (18, 18.0), (28, 28.0), (42, 42.0)];

// =============================================================================
// 1. Interactive Export Modal
// =============================================================================

/// Reactive state backing [`export_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportModalState {
    /// Whether the Interactive Export Options modal is currently visible.
    pub open: bool,
    /// Selected output format (`PDF 1.7` through `PDFPC`).
    pub action: TypstExportAction,
    /// Optional page range filter (`e.g. "1-5, 8"`). Blank exports all pages.
    pub pages: String,
    /// Raster PNG resolution in PPI (`72..=600`).
    pub ppi: u32,
    /// Request a transparent page background for PNG/SVG exports (`--fill transparent`).
    pub transparent_bg: bool,
    /// Merge all pages vertically into one PNG or SVG artifact (`--merged`).
    pub merged: bool,
    /// Optional vertical gap between merged pages (`e.g. "12pt"`).
    pub merged_gap: String,
    /// Enable PDF accessibility tagging (`false` emits `--no-pdf-tags`).
    pub pdf_tagged: bool,
}

impl Default for ExportModalState {
    fn default() -> Self {
        Self {
            open: false,
            action: TypstExportAction::Pdf17,
            pages: String::new(),
            ppi: 144,
            transparent_bg: false,
            merged: false,
            merged_gap: String::new(),
            pdf_tagged: true,
        }
    }
}

impl ExportModalState {
    /// Converts this modal state into validated `ecclesia_typst::ExportOptions`.
    #[must_use]
    pub fn to_export_options(&self) -> ExportOptions {
        let pages = {
            let trimmed = self.pages.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        };
        let ppi = if self.action == TypstExportAction::Png {
            Some(self.ppi.clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI))
        } else {
            None
        };
        let merged = self.action.is_image_export() && self.merged;
        let merged_gap = if merged {
            let trimmed = self.merged_gap.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        } else {
            None
        };
        let transparent_bg = self.action.is_image_export() && self.transparent_bg;
        let pdf_tags = if self.action.is_pdf() {
            Some(self.pdf_tagged)
        } else {
            None
        };

        ExportOptions {
            pages,
            ppi,
            transparent_bg,
            merged,
            merged_gap,
            pdf_tags,
        }
    }

    /// Converts this modal state into an `ecclesia_typst::ExportFormat`.
    #[must_use]
    pub fn to_export_format(&self) -> ExportFormat {
        let opts = self.to_export_options();
        self.action
            .to_export_format(self.ppi.clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI), &opts)
    }

    /// Human-readable one-line summary of the selected export target and active CLI flags.
    #[must_use]
    pub fn summary_line(&self) -> String {
        let mut parts = vec![self.action.label().to_owned()];
        if !self.pages.trim().is_empty() {
            parts.push(format!("pages {}", self.pages.trim()));
        }
        if self.action == TypstExportAction::Png {
            parts.push(format!(
                "{} PPI",
                self.ppi.clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI)
            ));
        }
        if self.action.is_image_export() && self.transparent_bg {
            parts.push("transparent".to_owned());
        }
        if self.action.is_image_export() && self.merged {
            parts.push("merged".to_owned());
        }
        if self.action.is_pdf() {
            parts.push(if self.pdf_tagged {
                "tagged PDF".to_owned()
            } else {
                "untagged PDF".to_owned()
            });
        }
        parts.join(" | ")
    }
}

/// Renders the centered Interactive Export Options modal.
pub(crate) fn export_modal_view(
    state: Signal<ExportModalState>,
    on_export_now: impl Fn(TypstExportAction, ExportOptions) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    bind_escape_close(on_close);

    let mut format_grid = view().flex_row().flex_wrap().gap_1();
    for action in TypstExportAction::ALL {
        let is_selected = move || state.with(|s| s.action == action);
        format_grid = format_grid.child(
            button()
                .on_press(move || state.update(|s| s.action = action))
                .accessibility_label(format!("Select export format {}", action.label()))
                .selected(is_selected)
                .cursor(Cursor::Pointer)
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .border_curve(BorderCurve::Continuous)
                .border_1()
                .border_color(move || {
                    if is_selected() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if is_selected() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_selected() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text(action.label())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if is_selected() {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        );
    }

    let is_pdf_action = |action: TypstExportAction| {
        matches!(
            action,
            TypstExportAction::Pdf17
                | TypstExportAction::PdfA2b
                | TypstExportAction::PdfA3b
                | TypstExportAction::PdfUa1
        )
    };
    let is_image_action = |action: TypstExportAction| {
        matches!(action, TypstExportAction::Png | TypstExportAction::Svg)
    };

    view()
        .test_id("typst-export-modal")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .child(dismiss_backdrop("Dismiss Export Options Modal", on_close))
        .child(
            view()
                .mt(px(48.0))
                .w(px(560.0))
                .p_4()
                .gap_3()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                // Header
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Download, 16.0))
                        .child(
                            text("Interactive Typst Export")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || state.with(|s| s.action.label())))
                        .child(view().flex_1())
                        .child(close_action_button("Close", "Close (Esc)", on_close)),
                )
                // Format selector
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(modal_section_label("OUTPUT FORMAT"))
                        .child(format_grid),
                )
                // Page range input (only for paged outputs: PDF, PNG, SVG)
                .child(when(
                    move || state.with(|s| is_pdf_action(s.action) || is_image_action(s.action)),
                    move || {
                        view()
                            .flex_col()
                            .gap_1()
                            .child(modal_section_label("PAGE RANGE (OPTIONAL)"))
                            .child(
                                input()
                                    .value(move || state.with(|s| s.pages.clone()))
                                    .on_change(move |next: &str| {
                                        state.update(|s| s.pages = next.to_owned());
                                    })
                                    .placeholder("All pages (e.g. 1-5, 8)")
                                    .placeholder_color(|| color(theme().muted_foreground))
                                    .caret_color(|| color(theme().primary))
                                    .auto_correct(false)
                                    .w_full()
                                    .h(px(30.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .focus(|s| s.border_color(move || theme().primary))
                                    .text_xs()
                                    .text_color(move || theme().foreground),
                            )
                    },
                ))
                // Custom PNG PPI stepper & presets (ONLY shown when PNG output is selected;
                // PDF exports compile directly as native vector PDF via Typst!)
                .child(when(
                    move || state.with(|s| s.action == TypstExportAction::Png),
                    move || {
                        let mut ppi_row = view().flex_row().items_center().gap_1();
                        for preset in PNG_PPI_PRESETS {
                            let is_preset = move || state.with(|s| s.ppi == preset);
                            ppi_row = ppi_row.child(
                                button()
                                    .on_press(move || state.update(|s| s.ppi = preset))
                                    .accessibility_label(format!(
                                        "Set PNG resolution to {preset} PPI"
                                    ))
                                    .selected(is_preset)
                                    .cursor(Cursor::Pointer)
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .border_1()
                                    .border_color(move || {
                                        if is_preset() {
                                            theme().primary
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .bg(move || {
                                        if is_preset() {
                                            theme().primary
                                        } else {
                                            theme().secondary
                                        }
                                    })
                                    .hover(move |s| {
                                        s.bg(move || {
                                            if is_preset() {
                                                theme().primary.opacity(0.88)
                                            } else {
                                                theme().accent
                                            }
                                        })
                                    })
                                    .active(|s| s.opacity(0.84))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(text(format!("{preset}")).text_xs().text_color(
                                        move || {
                                            if is_preset() {
                                                theme().primary_foreground
                                            } else {
                                                theme().secondary_foreground
                                            }
                                        },
                                    )),
                            );
                        }
                        view()
                            .flex_col()
                            .gap_1()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(modal_section_label("PNG RESOLUTION (72..=600 PPI)"))
                                    .child(view().flex_1())
                                    .child(pill_badge(move || {
                                        format!(
                                            "{} PPI",
                                            state.with(|s| {
                                                s.ppi.clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI)
                                            })
                                        )
                                    })),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(stepper_button(Icon::Minus, "Decrease PNG PPI", move || {
                                        state.update(|s| {
                                            s.ppi = s
                                                .ppi
                                                .saturating_sub(24)
                                                .clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI);
                                        });
                                    }))
                                    .child(
                                        text(move || {
                                            format!(
                                                "{} PPI",
                                                state.with(|s| {
                                                    s.ppi.clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI)
                                                })
                                            )
                                        })
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                    )
                                    .child(stepper_button(Icon::Plus, "Increase PNG PPI", move || {
                                        state.update(|s| {
                                            s.ppi = s
                                                .ppi
                                                .saturating_add(24)
                                                .clamp(MIN_EXPORT_PPI, MAX_EXPORT_PPI);
                                        });
                                    }))
                                    .child(view().flex_1())
                                    .child(ppi_row),
                            )
                    },
                ))
                // Export Option Toggles (format-aware: only show PDF flags for PDF and PNG/SVG flags for PNG/SVG)
                .child(when(
                    move || state.with(|s| is_pdf_action(s.action) || is_image_action(s.action)),
                    move || {
                        view()
                            .flex_col()
                            .gap_1()
                            .child(modal_section_label("EXPORT FLAGS"))
                            .child(when(
                                move || state.with(|s| is_image_action(s.action)),
                                move || {
                                    view()
                                        .flex_col()
                                        .gap_1()
                                        .child(toggle_option_row(
                                            "Transparent Background",
                                            "Emit --fill transparent for PNG/SVG exports",
                                            move || state.with(|s| s.transparent_bg),
                                            move || {
                                                state.update(|s| {
                                                    s.transparent_bg = !s.transparent_bg;
                                                });
                                            },
                                        ))
                                        .child(toggle_option_row(
                                            "Merged Single Image",
                                            "Join all pages vertically into a single PNG/SVG (--merged)",
                                            move || state.with(|s| s.merged),
                                            move || state.update(|s| s.merged = !s.merged),
                                        ))
                                        .child(when(
                                            move || state.with(|s| s.merged),
                                            move || {
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .pl(px(8.0))
                                                    .child(
                                                        text("Merged gap:")
                                                            .text_xs()
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    )
                                                    .child(
                                                        input()
                                                            .value(move || {
                                                                state.with(|s| s.merged_gap.clone())
                                                            })
                                                            .on_change(move |next: &str| {
                                                                state.update(|s| {
                                                                    s.merged_gap = next.to_owned();
                                                                });
                                                            })
                                                            .placeholder("e.g. 12pt (optional)")
                                                            .placeholder_color(|| {
                                                                color(theme().muted_foreground)
                                                            })
                                                            .caret_color(|| color(theme().primary))
                                                            .auto_correct(false)
                                                            .flex_1()
                                                            .h(px(26.0))
                                                            .px(px(6.0))
                                                            .rounded(px(5.0))
                                                            .border_curve(BorderCurve::Continuous)
                                                            .bg(move || theme().background)
                                                            .border_1()
                                                            .border_color(move || theme().input)
                                                            .focus(|s| {
                                                                s.border_color(move || {
                                                                    theme().primary
                                                                })
                                                            })
                                                            .text_xs()
                                                            .text_color(move || theme().foreground),
                                                    )
                                            },
                                        ))
                                },
                            ))
                            .child(when(
                                move || state.with(|s| is_pdf_action(s.action)),
                                move || {
                                    view()
                                        .flex_col()
                                        .gap_1()
                                        .child(toggle_option_row(
                                            "PDF Tagged (Accessibility)",
                                            "Compiles native vector PDF directly via Typst (uncheck for --no-pdf-tags)",
                                            move || state.with(|s| s.pdf_tagged),
                                            move || state.update(|s| s.pdf_tagged = !s.pdf_tagged),
                                        ))
                                },
                            ))
                    },
                ))
                // Summary bar + Footer Actions
                .child(
                    view()
                        .pt_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || state.with(ExportModalState::summary_line))
                                .text_xs()
                                .text_color(move || theme().muted_foreground)
                                .min_w(px(0.0))
                                .flex_1(),
                        )
                        .child(close_action_button("Cancel", "Cancel (Esc)", on_close))
                        .child(action_button(
                            "Export Now",
                            ButtonVariant::Primary,
                            move || {
                                let snap = state.get_untracked();
                                let action = snap.action;
                                let opts = snap.to_export_options();
                                on_export_now(action, opts);
                                on_close();
                            },
                        )),
                ),
        )
}

// =============================================================================
// 2. Interactive Typst Matrix Generator Modal
// =============================================================================

/// Reactive state backing [`matrix_modal_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixModalState {
    /// Whether the Typst Matrix Generator modal is open.
    pub open: bool,
    /// Number of matrix rows (`1..=12`).
    pub rows: usize,
    /// Number of matrix columns (`1..=12`).
    pub cols: usize,
}

impl Default for MatrixModalState {
    fn default() -> Self {
        Self {
            open: false,
            rows: 3,
            cols: 3,
        }
    }
}

impl MatrixModalState {
    /// Returns the raw LSP-style snippet from `ecclesia_typst::generate_typst_matrix_snippet`.
    #[must_use]
    pub fn snippet_typst(self) -> String {
        generate_typst_matrix_snippet(
            self.rows.clamp(MIN_MATRIX_DIM, MAX_MATRIX_DIM),
            self.cols.clamp(MIN_MATRIX_DIM, MAX_MATRIX_DIM),
        )
    }

    /// Returns clean, immediately valid Typst `mat(...)` source with snippet tabstop markers
    /// expanded to their default `"0"` entries for live preview and direct editor insertion.
    #[must_use]
    pub fn preview_typst(self) -> String {
        strip_snippet_tabstops(&self.snippet_typst())
    }
}

/// Strips `${n:default}` and `$0` LSP snippet markers so the generated Typst `mat(...)` block
/// compiles directly when inserted as plain text.
#[must_use]
fn strip_snippet_tabstops(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if bytes.get(i + 1) == Some(&b'{')
                && let Some(rel_close) = raw[i + 2..].find('}')
            {
                let inner = &raw[i + 2..i + 2 + rel_close];
                if let Some((_, default_val)) = inner.split_once(':') {
                    out.push_str(default_val);
                }
                i = i + 2 + rel_close + 1;
                continue;
            }
            if bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                i += 2;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Renders the centered Interactive `Rows × Cols` Typst Matrix Generator modal (`1..=12`).
pub(crate) fn matrix_modal_view(
    state: Signal<MatrixModalState>,
    on_insert: impl Fn(String) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    bind_escape_close(on_close);

    let mut presets = view().flex_row().items_center().gap_1();
    for (r, c) in [(2usize, 2usize), (3, 3), (4, 4)] {
        let is_active = move || state.with(|s| s.rows == r && s.cols == c);
        presets = presets.child(
            button()
                .on_press(move || {
                    state.update(|s| {
                        s.rows = r;
                        s.cols = c;
                    });
                })
                .accessibility_label(format!("Preset {r} by {c} matrix"))
                .selected(is_active)
                .cursor(Cursor::Pointer)
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_curve(BorderCurve::Continuous)
                .border_1()
                .border_color(move || {
                    if is_active() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if is_active() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_active() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(text(format!("{r}×{c}")).text_xs().text_color(move || {
                    if is_active() {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                })),
        );
    }

    view()
        .test_id("typst-matrix-modal")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .child(dismiss_backdrop("Dismiss Matrix Generator Modal", on_close))
        .child(
            view()
                .mt(px(64.0))
                .w(px(440.0))
                .p_4()
                .gap_3()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                // Header
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::LayoutGrid, 16.0))
                        .child(
                            text("Typst Matrix Generator")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            state.with(|s| format!("{} × {}", s.rows, s.cols))
                        }))
                        .child(view().flex_1())
                        .child(close_action_button("Close", "Close (Esc)", on_close)),
                )
                // Quick Presets Row
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(modal_section_label("PRESETS"))
                        .child(presets),
                )
                // Rows & Cols Steppers (1..=12)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(16.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("Rows")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(stepper_button(
                                    Icon::Minus,
                                    "Decrease matrix rows",
                                    move || {
                                        state.update(|s| {
                                            s.rows = s.rows.saturating_sub(1).max(MIN_MATRIX_DIM);
                                        });
                                    },
                                ))
                                .child(
                                    text(move || state.with(|s| s.rows.to_string()))
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(stepper_button(
                                    Icon::Plus,
                                    "Increase matrix rows",
                                    move || {
                                        state.update(|s| {
                                            s.rows = (s.rows + 1).min(MAX_MATRIX_DIM);
                                        });
                                    },
                                )),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("Cols")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(stepper_button(
                                    Icon::Minus,
                                    "Decrease matrix columns",
                                    move || {
                                        state.update(|s| {
                                            s.cols = s.cols.saturating_sub(1).max(MIN_MATRIX_DIM);
                                        });
                                    },
                                ))
                                .child(
                                    text(move || state.with(|s| s.cols.to_string()))
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(stepper_button(
                                    Icon::Plus,
                                    "Increase matrix columns",
                                    move || {
                                        state.update(|s| {
                                            s.cols = (s.cols + 1).min(MAX_MATRIX_DIM);
                                        });
                                    },
                                )),
                        ),
                )
                // Live mat(...) Preview
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(modal_section_label("LIVE TYPST PREVIEW"))
                        .child(
                            scroll()
                                .smooth_wheel(true)
                                .w_full()
                                .max_h(px(180.0))
                                .rounded(px(8.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    view().p_2().child(
                                        text(move || state.with(|s| s.preview_typst()))
                                            .text_xs()
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .text_color(move || theme().foreground),
                                    ),
                                ),
                        ),
                )
                // Footer Actions
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .pt_1()
                        .child(close_action_button("Cancel", "Cancel (Esc)", on_close))
                        .child(action_button("Insert", ButtonVariant::Primary, move || {
                            let typst_code = state.with_untracked(|s| s.preview_typst());
                            on_insert(typst_code);
                            on_close();
                        })),
                ),
        )
}

// =============================================================================
// 3. Periscope Hover Card
// =============================================================================

/// Reactive state backing [`hover_periscope_card`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HoverPeriscopeState {
    /// Whether the hover tooltip card is currently visible.
    pub open: bool,
    /// Horizontal anchor coordinate in root window logical points.
    pub x: f32,
    /// Vertical anchor coordinate in root window logical points.
    pub y: f32,
    /// Hover documentation and optional Tinymist Periscope SVG data URI.
    pub info: LspHoverInfo,
    /// Optional inline RGBA color swatch `(r, g, b, a)` with channels in `0.0..=1.0`.
    pub color_swatch: Option<(f32, f32, f32, f32)>,
}

impl HoverPeriscopeState {
    /// Attaches an [`LspColorInfo`] color swatch to this hover card state.
    pub fn set_lsp_color(&mut self, color_info: Option<LspColorInfo>) {
        self.color_swatch = color_info.map(|c| (c.red, c.green, c.blue, c.alpha));
    }
}

/// Renders the legacy floating mouse-hover tooltip anchored near `(x, y)` (superseded by
/// [`crate::typst_hover::typst_hover_widget`] with sticky scroll & actions).
#[allow(dead_code)]
pub(crate) fn hover_periscope_card(
    state: Signal<HoverPeriscopeState>,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .test_id("typst-hover-periscope-card")
        .absolute()
        .left(move || px(state.with(|s| s.x.clamp(12.0, 920.0))))
        .top(move || px(state.with(|s| s.y.clamp(36.0, 560.0))))
        .w(px(380.0))
        .max_h(px(360.0))
        .flex_col()
        .rounded(px(10.0))
        .border_curve(BorderCurve::Continuous)
        .shadow_lg()
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        // Header Bar
        .child(
            view()
                .px(px(10.0))
                .py(px(6.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view(Icon::BookOpen, 13.0))
                .child(
                    text(move || {
                        if state.with(|s| {
                            s.info
                                .periscope_svg_uri
                                .as_deref()
                                .is_some_and(|u| !u.is_empty())
                        }) {
                            "Tinymist Periscope Hover"
                        } else {
                            "Tinymist Hover"
                        }
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().popover_foreground)
                    .flex_1(),
                )
                .child(close_x_button(
                    "Dismiss Hover Card",
                    20.0,
                    11.0,
                    4.0,
                    on_close,
                )),
        )
        // Body
        .child(
            scroll().smooth_wheel(true).w_full().max_h(px(320.0)).child(
                view()
                    .flex_col()
                    .p_3()
                    .gap_2()
                    // Periscope live rendered SVG image when present
                    .child(when(
                        move || {
                            state.with(|s| {
                                s.info
                                    .periscope_svg_uri
                                    .as_deref()
                                    .is_some_and(|u| !u.is_empty())
                            })
                        },
                        move || {
                            view()
                                .w_full()
                                .p_2()
                                .rounded(px(8.0))
                                .bg(white())
                                .border_1()
                                .border_color(move || theme().border)
                                .items_center()
                                .justify_center()
                                .child(
                                    image(move || {
                                        state.with(|s| {
                                            s.info.periscope_svg_uri.clone().unwrap_or_default()
                                        })
                                    })
                                    .w_full()
                                    .h(px(140.0))
                                    .object_fit(ResizeMode::Contain),
                                )
                        },
                    ))
                    // Optional inline color swatch preview
                    .child(when(
                        move || state.with(|s| s.color_swatch.is_some()),
                        move || {
                            view()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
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
                                            .map_or_else(String::new, |(r, g, b, a)| {
                                                format_rgba_hex(r, g, b, a)
                                            })
                                    })
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().secondary_foreground),
                                )
                        },
                    ))
                    // Clean documentation / value text
                    .child(when(
                        move || state.with(|s| !s.info.contents.trim().is_empty()),
                        move || {
                            text(move || state.with(|s| s.info.contents.trim().to_owned()))
                                .text_xs()
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .text_color(move || theme().popover_foreground)
                        },
                    )),
            ),
        )
}

/// Formats normalized RGBA `(0.0..=1.0)` channels into `#RRGGBB` or `#RRGGBBAA`.
#[must_use]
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
// 4. Code Actions Popover (Mod+.)
// =============================================================================

/// Reactive state backing [`code_actions_popover`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CodeActionsState {
    /// Whether the `Mod+.` quick-fix & refactor popover is open.
    pub open: bool,
    /// Horizontal anchor coordinate near the editor caret.
    pub x: f32,
    /// Vertical anchor coordinate near the editor caret.
    pub y: f32,
    /// Quick-fix and refactor actions returned by `tinymist lsp`.
    pub actions: Vec<LspCodeAction>,
    /// Currently highlighted row index for Up/Down/Enter navigation.
    pub selected_index: usize,
}

/// Renders the floating `Mod+.` quick-fix & refactor popover anchored near the editor caret.
pub(crate) fn code_actions_popover(
    state: Signal<CodeActionsState>,
    on_apply: impl Fn(LspCodeAction) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let nav_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    on_key_with(
        "escape",
        KeyOptions {
            repeat: false,
            ..nav_opts
        },
        move |_| on_close(),
    );
    on_key_with("down", nav_opts, move |_| {
        let count = state.with_untracked(|s| s.actions.len());
        if count > 0 {
            state.update(|s| {
                s.selected_index = (s.selected_index + 1) % count;
            });
        }
    });
    on_key_with("up", nav_opts, move |_| {
        let count = state.with_untracked(|s| s.actions.len());
        if count > 0 {
            state.update(|s| {
                s.selected_index = s.selected_index.checked_sub(1).unwrap_or(count - 1);
            });
        }
    });
    on_key_with(
        "enter",
        KeyOptions {
            repeat: false,
            ..nav_opts
        },
        move |_| {
            let chosen = state.with_untracked(|s| {
                if s.actions.is_empty() {
                    None
                } else {
                    let idx = s.selected_index.min(s.actions.len() - 1);
                    s.actions.get(idx).cloned()
                }
            });
            if let Some(action) = chosen {
                on_apply(action);
                on_close();
            }
        },
    );

    view()
        .test_id("typst-code-actions-popover")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .child(dismiss_backdrop("Dismiss Code Actions Popover", on_close))
        .child(
            view()
                .absolute()
                .left(move || px(state.with(|s| s.x.clamp(16.0, 880.0))))
                .top(move || px(state.with(|s| s.y.clamp(42.0, 500.0))))
                .w(px(360.0))
                .max_h(px(300.0))
                .flex_col()
                .rounded(px(10.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .overflow_hidden()
                // Header
                .child(
                    view()
                        .px(px(10.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Zap, 14.0))
                        .child(
                            text("Quick Fixes & Refactors")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground)
                                .flex_1(),
                        )
                        .child(keycap("Mod+."))
                        .child(keycap("Esc")),
                )
                // Action List
                .child(
                    scroll().smooth_wheel(true).w_full().max_h(px(250.0)).child(
                        view()
                            .flex_col()
                            .p_2()
                            .gap_1()
                            .child(when(
                                move || state.with(|s| s.actions.is_empty()),
                                move || {
                                    text("No quick fixes or refactorings available at cursor.")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground)
                                },
                            ))
                            .child(each(
                                move || {
                                    state.with(|s| {
                                        s.actions
                                            .iter()
                                            .enumerate()
                                            .map(|(i, a)| (i, a.clone()))
                                            .collect::<Vec<_>>()
                                    })
                                },
                                |(idx, act)| (*idx, act.title.clone()),
                                move |row_sig, _pos| {
                                    let (row_idx, action) = row_sig.get_untracked();
                                    let kind_pill = short_code_action_kind(action.kind.as_deref());
                                    let is_preferred = action.is_preferred;
                                    let title = action.title.clone();
                                    let a11y = format!("Apply code action: {title}");
                                    let action_for_click = action;

                                    button()
                                        .on_press(move || {
                                            on_apply(action_for_click.clone());
                                            on_close();
                                        })
                                        .accessibility_label(a11y)
                                        .cursor(Cursor::Pointer)
                                        .selected(move || {
                                            state.with(|s| s.selected_index == row_idx)
                                        })
                                        .w_full()
                                        .px(px(8.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .hover(|s| s.bg(move || theme().accent))
                                        .selected_style(|s| s.bg(move || theme().accent))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .child(pill_badge(kind_pill))
                                        .child(
                                            text(title)
                                                .text_xs()
                                                .text_color(move || theme().popover_foreground)
                                                .min_w(px(0.0))
                                                .flex_1(),
                                        )
                                        .child(when(
                                            move || is_preferred,
                                            move || pill_badge("Preferred"),
                                        ))
                                        .child(
                                            text("Apply")
                                                .text_size(px(10.0))
                                                .text_color(move || theme().primary),
                                        )
                                },
                            )),
                    ),
                ),
        )
}

fn short_code_action_kind(kind: Option<&str>) -> String {
    match kind {
        Some(k) if k.starts_with("quickfix") => "fix".to_owned(),
        Some(k) if k.starts_with("refactor.rewrite") => "rewrite".to_owned(),
        Some(k) if k.starts_with("refactor.extract") => "extract".to_owned(),
        Some(k) if k.starts_with("refactor") => "refactor".to_owned(),
        Some(k) if k.starts_with("source") => "source".to_owned(),
        Some(other) if !other.is_empty() => other.to_owned(),
        _ => "action".to_owned(),
    }
}

// =============================================================================
// 5. Review Comment Composer Modal
// =============================================================================

/// Reactive state backing [`review_comment_composer_modal`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommentComposerState {
    /// Whether the Review Comment Composer modal is visible.
    pub open: bool,
    /// Workspace-relative file key for the commented document.
    pub file_key: String,
    /// 0-based start line of the anchored selection.
    pub start_line: u32,
    /// 0-based start column of the anchored selection.
    pub start_col: u32,
    /// 0-based end line of the anchored selection.
    pub end_line: u32,
    /// 0-based end column of the anchored selection.
    pub end_col: u32,
    /// Quoted source excerpt from the active editor selection.
    pub quote: String,
    /// When `Some(comment_id)`, posts a reply to that thread instead of creating a new comment.
    pub reply_to_comment_id: Option<String>,
    /// Author display name (falls back to `"Author"` if blank).
    pub author: String,
    /// Draft comment or reply body text.
    pub body: String,
}

/// Renders the compact modal for entering a new review comment or threaded reply anchored to the
/// active editor selection.
pub(crate) fn review_comment_composer_modal(
    state: Signal<CommentComposerState>,
    on_submit: impl Fn(CommentComposerState) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    bind_escape_close(on_close);

    let submit_if_valid = move || {
        let mut snap = state.get_untracked();
        if snap.body.trim().is_empty() {
            return;
        }
        snap.body = snap.body.trim().to_owned();
        if snap.author.trim().is_empty() {
            snap.author = "Author".to_owned();
        } else {
            snap.author = snap.author.trim().to_owned();
        }
        on_submit(snap);
        on_close();
    };

    view()
        .test_id("typst-review-comment-composer")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .child(dismiss_backdrop(
            "Dismiss Review Comment Composer",
            on_close,
        ))
        .child(
            view()
                .mt(px(72.0))
                .w(px(460.0))
                .p_4()
                .gap_3()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                // Header
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::FileText, 15.0))
                        .child(
                            text(move || {
                                if state.with(|s| s.reply_to_comment_id.is_some()) {
                                    "Reply to Review Comment"
                                } else {
                                    "Add Review Comment"
                                }
                            })
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                        )
                        .child(pill_badge(move || {
                            state.with(|s| {
                                if s.end_line > s.start_line {
                                    format!("L{}-L{}", s.start_line + 1, s.end_line + 1)
                                } else {
                                    format!("L{}", s.start_line + 1)
                                }
                            })
                        }))
                        .child(view().flex_1())
                        .child(close_action_button("Close", "Close (Esc)", on_close)),
                )
                // Quoted excerpt when present
                .child(when(
                    move || state.with(|s| !s.quote.trim().is_empty()),
                    move || {
                        view()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .border_curve(BorderCurve::Continuous)
                            .bg(move || theme().primary.opacity(0.08))
                            .border_1()
                            .border_color(move || theme().primary.opacity(0.38))
                            .child(
                                text(move || state.with(|s| s.quote.trim().to_owned()))
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                ))
                // Author input
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(modal_section_label("AUTHOR"))
                        .child(
                            input()
                                .value(move || state.with(|s| s.author.clone()))
                                .on_change(move |next: &str| {
                                    state.update(|s| s.author = next.to_owned());
                                })
                                .placeholder("Author")
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .w_full()
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().input)
                                .focus(|s| s.border_color(move || theme().primary))
                                .text_xs()
                                .text_color(move || theme().foreground),
                        ),
                )
                // Multiline comment body
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(modal_section_label("COMMENT"))
                        .child(
                            input()
                                .multiline(true)
                                .auto_focus(true)
                                .value(move || state.with(|s| s.body.clone()))
                                .on_change(move |next: &str| {
                                    state.update(|s| s.body = next.to_owned());
                                })
                                .placeholder("Write review feedback, suggestion, or question...")
                                .placeholder_color(|| color(theme().muted_foreground))
                                .caret_color(|| color(theme().primary))
                                .w_full()
                                .h(px(96.0))
                                .p_2()
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().input)
                                .focus(|s| s.border_color(move || theme().primary))
                                .text_xs()
                                .text_color(move || theme().foreground),
                        ),
                )
                // Footer Actions
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(close_action_button("Cancel", "Cancel (Esc)", on_close))
                        .child(action_button_disabled(
                            move || {
                                if state.with(|s| s.reply_to_comment_id.is_some()) {
                                    "Post Reply"
                                } else {
                                    "Post Comment"
                                }
                            },
                            ButtonVariant::Primary,
                            move || state.with(|s| s.body.trim().is_empty()),
                            submit_if_valid,
                        )),
                ),
        )
}

// =============================================================================
// 6. Inline Image & Font Asset Previewer Pane
// =============================================================================

/// Visual asset category supported by [`asset_preview_pane`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AssetPreviewKind {
    /// Raster or vector image asset (`.png`, `.jpg`, `.jpeg`, `.svg`, `.gif`, `.webp`).
    #[default]
    Image,
    /// OpenType / TrueType / Web font asset (`.ttf`, `.otf`, `.ttc`, `.woff`, `.woff2`).
    Font,
}

/// Metadata descriptor for an opened image or font asset rendered inside [`asset_preview_pane`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssetPreviewInfo {
    /// Asset preview category (`Image` or `Font`).
    pub kind: AssetPreviewKind,
    /// Absolute or workspace file path of the opened asset.
    pub path: PathBuf,
    /// Display filename (`path.file_name()`).
    pub file_name: String,
    /// Lowercase file extension without leading dot (`png`, `svg`, `ttf`, `otf`, ...).
    pub extension: String,
    /// Source URI / filesystem path passed directly to `nsh_core::prelude::image(...)`.
    pub source_uri: String,
    /// File size in bytes when readable from disk.
    pub file_size_bytes: u64,
    /// Human-readable image dimensions (e.g. `"1920 × 1080 px"` or `"612 × 792 pt"`), if parsed.
    pub dimensions_label: Option<String>,
    /// Resolved font family name (for [`AssetPreviewKind::Font`]).
    pub font_family: String,
    /// Workspace-relative path string used for one-click `#image("...")` insertion.
    pub relative_path: String,
}

impl AssetPreviewInfo {
    /// Inspects `path` on disk and builds an [`AssetPreviewInfo`] if its extension is a supported
    /// image (`.png`/`.jpg`/`.jpeg`/`.svg`/`.gif`/`.webp`) or font (`.ttf`/`.otf`/`.ttc`/`.woff`/`.woff2`).
    #[must_use]
    pub fn from_path(path: &Path, workspace_root: Option<&Path>) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        let kind = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "svg" | "gif" | "webp" => AssetPreviewKind::Image,
            "ttf" | "otf" | "ttc" | "woff" | "woff2" => AssetPreviewKind::Font,
            _ => return None,
        };

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset")
            .to_owned();
        let file_size_bytes = fs::metadata(path).map_or(0, |m| m.len());
        let relative_path = workspace_root
            .and_then(|root| path.strip_prefix(root).ok())
            .map_or_else(
                || file_name.clone(),
                |rel| rel.to_string_lossy().replace('\\', "/"),
            );

        let (dimensions_label, font_family) = match kind {
            AssetPreviewKind::Image => (inspect_image_dimensions_label(path, &ext), String::new()),
            AssetPreviewKind::Font => {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Font")
                    .to_owned();
                let resolved = fs::read(path)
                    .ok()
                    .and_then(|bytes| nsh_core::font_family(&bytes).ok())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or(stem);
                (None, resolved)
            }
        };

        Some(Self {
            kind,
            path: path.to_path_buf(),
            file_name,
            extension: ext,
            source_uri: path.to_string_lossy().into_owned(),
            file_size_bytes,
            dimensions_label,
            font_family,
            relative_path,
        })
    }

    /// Returns the Typst snippet for inserting this asset into a `.typ` document.
    #[must_use]
    pub fn typst_insert_snippet(&self) -> (String, &'static str) {
        match self.kind {
            AssetPreviewKind::Image => {
                let escaped = self.relative_path.replace('"', "\\\"");
                (
                    format!("#image(\"{escaped}\")\n"),
                    "Inserted Typst #image(...) snippet",
                )
            }
            AssetPreviewKind::Font => {
                let escaped = self.font_family.replace('"', "\\\"");
                (
                    format!("#set text(font: \"{escaped}\")\n"),
                    "Inserted Typst font rule",
                )
            }
        }
    }
}

/// Returns `true` if `path` has an image or font extension handled by [`asset_preview_pane`].
#[must_use]
pub fn is_previewable_asset_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "svg"
                    | "gif"
                    | "webp"
                    | "ttf"
                    | "otf"
                    | "ttc"
                    | "woff"
                    | "woff2"
            )
        })
}

/// Renders the inline visual previewer for opened `.png`/`.jpg`/`.svg`/`.gif`/`.webp` image assets
/// and `.ttf`/`.otf` font files (including a live `12pt` / `18pt` / `28pt` / `42pt` waterfall).
pub(crate) fn asset_preview_pane(
    asset: Signal<AssetPreviewInfo>,
    on_insert_typst_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let custom_specimen: Signal<String> =
        signal("The quick brown fox jumps over the lazy dog | 0123456789".to_owned());

    view()
        .test_id("typst-asset-preview-pane")
        .flex_1()
        .w_full()
        .h_full()
        .flex_col()
        .bg(move || theme().background)
        // Top Metadata & Action Header
        .child(
            view()
                .px(px(14.0))
                .py(px(10.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().card)
                .child(when(
                    move || asset.with(|a| a.kind == AssetPreviewKind::Image),
                    move || icon_view(Icon::Maximize, 16.0),
                ))
                .child(when(
                    move || asset.with(|a| a.kind == AssetPreviewKind::Font),
                    move || icon_view(Icon::Type, 16.0),
                ))
                .child(
                    text(move || asset.with(|a| a.file_name.clone()))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().card_foreground)
                        .min_w(px(0.0))
                        .flex_1(),
                )
                .child(pill_badge(move || {
                    asset.with(|a| a.extension.to_ascii_uppercase())
                }))
                .child(when(
                    move || asset.with(|a| a.dimensions_label.is_some()),
                    move || {
                        pill_badge(move || {
                            asset.with(|a| a.dimensions_label.clone().unwrap_or_default())
                        })
                    },
                ))
                .child(when(
                    move || asset.with(|a| a.file_size_bytes > 0),
                    move || pill_badge(move || asset.with(|a| format_file_size(a.file_size_bytes))),
                ))
                .child(action_button(
                    move || {
                        if asset.with(|a| a.kind == AssetPreviewKind::Image) {
                            "Insert #image(...)"
                        } else {
                            "Insert #set text(font)"
                        }
                    },
                    ButtonVariant::Primary,
                    move || {
                        let (snippet, status) =
                            asset.with_untracked(AssetPreviewInfo::typst_insert_snippet);
                        on_insert_typst_snippet(snippet, status);
                    },
                ))
                .child(close_action_button("Close", "Close (Esc)", on_close)),
        )
        // Image Asset Preview Body
        .child(when(
            move || asset.with(|a| a.kind == AssetPreviewKind::Image),
            move || {
                view()
                    .flex_1()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        view()
                            .flex_1()
                            .w_full()
                            .p_4()
                            .rounded(px(10.0))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .child(
                                image(move || asset.with(|a| a.source_uri.clone()))
                                    .w_full()
                                    .h_full()
                                    .object_fit(ResizeMode::Contain),
                            ),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(move || asset.with(|a| a.path.display().to_string()))
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().muted_foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(when(
                                move || asset.with(|a| a.dimensions_label.is_some()),
                                move || {
                                    text(move || {
                                        asset.with(|a| {
                                            a.dimensions_label.clone().unwrap_or_default()
                                        })
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground)
                                },
                            )),
                    )
            },
        ))
        // Font Specimen Waterfall Body (12pt / 18pt / 28pt / 42pt)
        .child(when(
            move || asset.with(|a| a.kind == AssetPreviewKind::Font),
            move || {
                let mut waterfall = view().flex_col().gap_3();
                for (pt_label, size_px) in FONT_WATERFALL_SIZES {
                    waterfall = waterfall.child(
                        view()
                            .p_3()
                            .gap_1()
                            .rounded(px(8.0))
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .flex_col()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(pill_badge(format!("{pt_label}pt")))
                                    .child(
                                        text(move || asset.with(|a| a.font_family.clone()))
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(
                                text(move || {
                                    let sample = custom_specimen.get();
                                    if sample.trim().is_empty() {
                                        "Ag  AaBbCcDdEeFfGg 0123456789".to_owned()
                                    } else {
                                        sample
                                    }
                                })
                                .font_family(move || asset.with(|a| a.font_family.clone()))
                                .text_size(px(size_px))
                                .line_height(px((size_px * 1.32).ceil()))
                                .text_color(move || theme().card_foreground),
                            ),
                    );
                }

                scroll().smooth_wheel(true).flex_1().w_full().child(
                    view()
                        .flex_col()
                        .p_4()
                        .gap_3()
                        // Hero Specimen Header
                        .child(
                            view()
                                .p_4()
                                .gap_2()
                                .rounded(px(10.0))
                                .bg(move || theme().secondary)
                                .border_1()
                                .border_color(move || theme().border)
                                .flex_col()
                                .child(
                                    text(move || asset.with(|a| a.font_family.clone()))
                                        .font_family(move || asset.with(|a| a.font_family.clone()))
                                        .text_size(px(32.0))
                                        .line_height(px(40.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("ABCDEFGHIJKLMNOPQRSTUVWXYZ  abcdefghijklmnopqrstuvwxyz  0123456789  !@#$%&*()")
                                        .font_family(move || asset.with(|a| a.font_family.clone()))
                                        .text_sm()
                                        .text_color(move || theme().secondary_foreground),
                                )
                                .child(
                                    text("Math & Typst: ∀x ∈ ℝ, ∑ αᵢ = ∫ f(x) dx  ≈  λ × π × ∞")
                                        .font_family(DEFAULT_MATH_FONT_STACK)
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        // Interactive Custom Specimen Input
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(modal_section_label("SPECIMEN TEXT"))
                                .child(
                                    input()
                                        .value(move || custom_specimen.get())
                                        .on_change(move |next: &str| {
                                            custom_specimen.set(next.to_owned());
                                        })
                                        .placeholder("Type custom text to test this typeface...")
                                        .placeholder_color(|| color(theme().muted_foreground))
                                        .caret_color(|| color(theme().primary))
                                        .flex_1()
                                        .h(px(28.0))
                                        .px(px(8.0))
                                        .rounded(px(6.0))
                                        .border_curve(BorderCurve::Continuous)
                                        .bg(move || theme().card)
                                        .border_1()
                                        .border_color(move || theme().input)
                                        .focus(|s| s.border_color(move || theme().primary))
                                        .text_xs()
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        // 12pt / 18pt / 28pt / 42pt Waterfall
                        .child(waterfall),
                )
            },
        ))
}

// =============================================================================
// Image Header Inspection & Shared Modal Helpers
// =============================================================================

/// Reads pixel or point dimensions from PNG, SVG, GIF, JPEG, or WebP headers without external
/// decoding crates.
#[must_use]
fn inspect_image_dimensions_label(path: &Path, ext: &str) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    match ext {
        "png" => read_png_dimensions(&bytes).map(|(w, h)| format!("{w} × {h} px")),
        "svg" => {
            let head_len = bytes.len().min(2048);
            let head = std::str::from_utf8(&bytes[..head_len]).ok()?;
            read_svg_dimensions_pt(head)
                .map(|(w, h)| format!("{:.0} × {:.0} pt", w.round(), h.round()))
        }
        "gif" => read_gif_dimensions(&bytes).map(|(w, h)| format!("{w} × {h} px")),
        "jpg" | "jpeg" => read_jpeg_dimensions(&bytes).map(|(w, h)| format!("{w} × {h} px")),
        "webp" => read_webp_dimensions(&bytes).map(|(w, h)| format!("{w} × {h} px")),
        _ => None,
    }
}

#[must_use]
fn read_gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 10 || (&bytes[0..6] != b"GIF87a" && &bytes[0..6] != b"GIF89a") {
        return None;
    }
    let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    (w > 0 && h > 0).then_some((w, h))
}

#[must_use]
fn read_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        let is_sof = matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        );
        if is_sof && seg_len >= 7 {
            let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
            let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += seg_len;
    }
    None
}

#[must_use]
fn read_webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 30 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let chunk = &bytes[12..16];
    if chunk == b"VP8X" {
        let w =
            (u32::from(bytes[24]) | (u32::from(bytes[25]) << 8) | (u32::from(bytes[26]) << 16)) + 1;
        let h =
            (u32::from(bytes[27]) | (u32::from(bytes[28]) << 8) | (u32::from(bytes[29]) << 16)) + 1;
        return Some((w, h));
    }
    if chunk == b"VP8 " && bytes[23..26] == [0x9D, 0x01, 0x2A] {
        let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF);
        let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if chunk == b"VP8L" && bytes[20] == 0x2F {
        let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
        let w = (bits & 0x3FFF) + 1;
        let h = ((bits >> 14) & 0x3FFF) + 1;
        return Some((w, h));
    }
    None
}

#[must_use]
fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn bind_escape_close(on_close: impl Fn() + Copy + 'static) {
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
        move |_| on_close(),
    );
}

fn dismiss_backdrop(
    a11y_label: &'static str,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(a11y_label)
        .on_press(on_close)
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
}

fn modal_section_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn stepper_button(
    icon: Icon,
    a11y_label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .tooltip(bar_tooltip(a11y_label))
        .cursor(Cursor::Pointer)
        .w(px(26.0))
        .h(px(26.0))
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_tinted(icon, 12.0, move || theme().foreground))
}

fn toggle_option_row(
    title: &'static str,
    description: &'static str,
    checked: impl Fn() -> bool + Copy + 'static,
    on_toggle: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_toggle)
        .accessibility_label(title)
        .selected(checked)
        .cursor(Cursor::Pointer)
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap_2()
        .bg(move || theme().background)
        .border_1()
        .border_color(move || {
            if checked() {
                theme().primary
            } else {
                theme().border
            }
        })
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .flex_1()
                .flex_col()
                .items_start()
                .child(
                    text(title)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(description)
                        .text_size(px(10.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(10.0))
                .bg(move || {
                    if checked() {
                        theme().primary
                    } else {
                        theme().muted
                    }
                })
                .child(
                    text(move || if checked() { "On" } else { "Off" })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if checked() {
                                theme().primary_foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
}

// =============================================================================
// 7. Rename Symbol Modal (`Shift+F2` -> `textDocument/rename`)
// =============================================================================

/// Reactive state backing [`rename_symbol_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenameSymbolState {
    /// Whether the Rename Symbol modal is currently open.
    pub open: bool,
    /// Original symbol identifier under the caret.
    pub original_name: String,
    /// User-edited replacement identifier.
    pub new_name: String,
    /// 0-based line where rename was triggered.
    pub line: u32,
    /// 0-based UTF-16 column where rename was triggered.
    pub col: u32,
}

/// Compact modal for renaming a Typst symbol across the active document or workspace via LSP.
pub(crate) fn rename_symbol_modal_view(
    state: Signal<RenameSymbolState>,
    on_submit: impl Fn(String) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    bind_escape_close(on_close);
    let submit_now = move || {
        let next = state.with_untracked(|s| s.new_name.trim().to_owned());
        if !next.is_empty() {
            on_submit(next);
        }
    };

    view()
        .test_id("rename-symbol-modal")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .justify_center()
        .child(dismiss_backdrop("Dismiss Rename Symbol Modal", on_close))
        .child(
            view()
                .w(px(380.0))
                .p_4()
                .gap_3()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(icon_view(Icon::Type, 14.0))
                        .child(
                            text("Rename Symbol")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(view().flex_1())
                        .child(keycap("Shift+F2")),
                )
                .child(
                    text(move || {
                        let orig = state.with(|s| s.original_name.clone());
                        format!("Rename {orig} across workspace (Tinymist LSP + buffer)")
                    })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    input()
                        .test_id("rename-symbol-input")
                        .value(move || state.with(|s| s.new_name.clone()))
                        .on_change(move |v: &str| {
                            state.update(|s| s.new_name = v.to_owned());
                        })
                        .on_submit(move |_: &str| submit_now())
                        .placeholder("New symbol name")
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .auto_correct(false)
                        .auto_focus(true)
                        .w_full()
                        .h(px(32.0))
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().input)
                        .focus(|s| s.border_color(move || theme().primary))
                        .text_sm()
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || theme().foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(close_action_button("Cancel", "Cancel (Esc)", on_close))
                        .child(action_button_disabled(
                            "Rename",
                            ButtonVariant::Primary,
                            move || state.with(|s| s.new_name.trim().is_empty()),
                            submit_now,
                        )),
                ),
        )
}

// =============================================================================
// 8. Find All References Popover (`Shift+F12` -> `textDocument/references`)
// =============================================================================

/// One clickable symbol reference row displayed in [`references_popover_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceItem {
    /// Target file path on disk (or empty when referring to an unsaved buffer).
    pub filepath: Option<PathBuf>,
    /// Short display filename (e.g. `"paper.typ"`).
    pub file_label: String,
    /// 0-based start line.
    pub line: u32,
    /// 0-based UTF-16 start column.
    pub col: u32,
    /// Trimmed source line preview snippet.
    pub preview_line: String,
}

/// Reactive state backing [`references_popover_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReferencesPopoverState {
    /// Whether the Find All References popover is visible.
    pub open: bool,
    /// Queried symbol name shown in the header.
    pub symbol_name: String,
    /// Returned reference entries.
    pub items: Vec<ReferenceItem>,
    /// Highlighted keyboard selection index.
    pub selected_idx: usize,
}

/// Floating Find All References list popover with keyboard Up/Down/Enter/Esc navigation.
pub(crate) fn references_popover_view(
    state: Signal<ReferencesPopoverState>,
    on_select: impl Fn(ReferenceItem) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    bind_escape_close(on_close);
    let key_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    on_key_with("down", key_opts, move |_| {
        state.update(|s| {
            if !s.items.is_empty() {
                s.selected_idx = (s.selected_idx + 1) % s.items.len();
            }
        });
    });
    on_key_with("up", key_opts, move |_| {
        state.update(|s| {
            if !s.items.is_empty() {
                s.selected_idx = s.selected_idx.checked_sub(1).unwrap_or(s.items.len() - 1);
            }
        });
    });
    on_key_with("enter", key_opts, move |_| {
        let picked = state.with_untracked(|s| s.items.get(s.selected_idx).cloned());
        if let Some(item) = picked {
            on_select(item);
        }
    });

    view()
        .test_id("references-popover")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .justify_center()
        .child(dismiss_backdrop("Dismiss References Popover", on_close))
        .child(
            view()
                .w(px(520.0))
                .max_h(px(420.0))
                .p_3()
                .gap_2()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_lg()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Search, 14.0))
                        .child(
                            text(move || {
                                state.with(|s| {
                                    format!("References for {} ({})", s.symbol_name, s.items.len())
                                })
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                        )
                        .child(view().flex_1())
                        .child(keycap("Shift+F12"))
                        .child(close_action_button("Close", "Close (Esc)", on_close)),
                )
                .child(when(
                    move || state.with(|s| s.items.is_empty()),
                    move || {
                        text("No references found at cursor.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(scroll().smooth_wheel(true).flex_1().child(
                    view().flex_col().gap_1().child(each(
                        move || {
                            state.with(|s| s.items.iter().cloned().enumerate().collect::<Vec<_>>())
                        },
                        |(idx, item)| {
                            format!("{idx}-{}-{}:{}", item.file_label, item.line, item.col)
                        },
                        move |row_sig, _| {
                            let (idx, item) = row_sig.get_untracked();
                            let item_click = item.clone();
                            let a11y_ref = format!(
                                "Jump to reference at {}:{}:{}",
                                item.file_label,
                                item.line + 1,
                                item.col + 1
                            );
                            button()
                                .on_press(move || on_select(item_click.clone()))
                                .accessibility_label(a11y_ref)
                                .cursor(Cursor::Pointer)
                                .selected(move || state.with(|s| s.selected_idx == idx))
                                .w_full()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .border_1()
                                .border_color(AdaptiveColor::TRANSPARENT)
                                .flex_col()
                                .items_start()
                                .gap(px(2.0))
                                .hover(|s| s.bg(move || theme().accent))
                                .selected_style(|s| {
                                    s.bg(move || theme().secondary)
                                        .border_color(move || theme().primary)
                                })
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    view()
                                        .w_full()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            text(format!(
                                                "{}:{}:{}",
                                                item.file_label,
                                                item.line + 1,
                                                item.col + 1
                                            ))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().primary),
                                        )
                                        .child(view().flex_1()),
                                )
                                .child(
                                    text(item.preview_line.clone())
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .text_color(move || theme().foreground),
                                )
                        },
                    )),
                )),
        )
}

// =============================================================================
// 9. Signature Help Parameter Tooltip (`(...)` / `Ctrl+Shift+Space`)
// =============================================================================

/// Reactive state backing [`signature_help_tooltip_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignatureHelpState {
    /// Whether the floating parameter hint bar is visible.
    pub open: bool,
    /// Parsed signature help payload from Tinymist LSP or offline Typst docs.
    pub help: LspSignatureHelp,
}

/// Compact non-blocking floating signature help tooltip bar displayed above the active editor.
pub(crate) fn signature_help_tooltip_view(
    state: Signal<SignatureHelpState>,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .test_id("signature-help-tooltip")
        .absolute()
        .top(px(82.0))
        .left(px(96.0))
        .max_w(px(540.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .border_curve(BorderCurve::Continuous)
        .shadow_lg()
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().primary)
        .flex_col()
        .gap(px(3.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(pill_badge("fn"))
                .child(
                    text(move || {
                        state.with(|s| {
                            let sig = s
                                .help
                                .signatures
                                .get(s.help.active_signature as usize)
                                .or_else(|| s.help.signatures.first());
                            sig.map_or_else(String::new, |si| si.label.clone())
                        })
                    })
                    .text_xs()
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground)
                    .flex_1(),
                )
                .child(close_x_button(
                    "Dismiss Signature Help",
                    20.0,
                    11.0,
                    4.0,
                    on_close,
                )),
        )
        .child(when(
            move || {
                state.with(|s| {
                    s.help
                        .signatures
                        .get(s.help.active_signature as usize)
                        .or_else(|| s.help.signatures.first())
                        .is_some_and(|si| !si.parameters.is_empty() || si.documentation.is_some())
                })
            },
            move || {
                text(move || {
                    state.with(|s| {
                        let Some(sig) = s
                            .help
                            .signatures
                            .get(s.help.active_signature as usize)
                            .or_else(|| s.help.signatures.first())
                        else {
                            return String::new();
                        };
                        let active_idx =
                            sig.active_parameter.unwrap_or(s.help.active_parameter) as usize;
                        let active_param = sig
                            .parameters
                            .get(active_idx)
                            .map(|p| format!("Active param: {}", p.label));
                        match (active_param, sig.documentation.as_deref()) {
                            (Some(p), Some(doc)) => format!("{p}: {doc}"),
                            (Some(p), None) => p,
                            (None, Some(doc)) => doc.to_owned(),
                            (None, None) => String::new(),
                        }
                    })
                })
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground)
            },
        ))
}

// =============================================================================
// 10. Interactive Typst Color Picker Popover (`rgb` / `luma` / `oklch`)
// =============================================================================

/// Curated 24-color academic & design swatch palette offered inside [`color_picker_popover_view`].
const COLOR_PICKER_SWATCHES: [(&str, u8, u8, u8); 24] = [
    ("Ink", 18, 24, 38),
    ("Slate", 71, 85, 105),
    ("Stone", 120, 113, 108),
    ("Paper", 248, 250, 252),
    ("Crimson", 220, 38, 38),
    ("Rose", 225, 29, 72),
    ("Coral", 249, 115, 22),
    ("Amber", 217, 119, 6),
    ("Gold", 234, 179, 8),
    ("Lime", 101, 163, 13),
    ("Emerald", 16, 185, 129),
    ("Teal", 13, 148, 136),
    ("Cyan", 8, 145, 178),
    ("Sky", 2, 132, 199),
    ("Cobalt", 37, 99, 235),
    ("Indigo", 79, 70, 229),
    ("Violet", 124, 58, 237),
    ("Purple", 147, 51, 234),
    ("Fuchsia", 192, 38, 211),
    ("Navy", 30, 58, 138),
    ("Forest", 20, 83, 45),
    ("Burgundy", 136, 19, 55),
    ("Espresso", 69, 26, 3),
    ("Silver", 203, 213, 225),
];

/// Reactive state backing [`color_picker_popover_view`].
#[derive(Debug, Clone, PartialEq)]
pub struct ColorPickerState {
    /// Whether the interactive color picker popover is currently open.
    pub open: bool,
    /// Anchor X coordinate in root window points.
    pub x: f32,
    /// Anchor Y coordinate in root window points.
    pub y: f32,
    /// Exact byte span `[byte_start, byte_end)` of the color literal in the active buffer.
    pub byte_start: usize,
    /// Exclusive UTF-8 byte offset of the color literal in the active buffer.
    pub byte_end: usize,
    /// Original color literal text (e.g. `rgb("#003366")`, `#003366`, `oklch(62%, 0.19, 255deg)`).
    pub original_literal: String,
    /// Original RGBA channels shown for before/after comparison.
    pub orig_rgb: (u8, u8, u8),
    /// Original alpha channel (`0..=255`).
    pub orig_a: u8,
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`, default `255` opaque).
    pub a: u8,
    /// Editable `#rrggbb` hex string synchronized with `(r, g, b)`.
    pub hex_input: String,
}

impl Default for ColorPickerState {
    fn default() -> Self {
        Self {
            open: false,
            x: 0.0,
            y: 0.0,
            byte_start: 0,
            byte_end: 0,
            original_literal: String::new(),
            orig_rgb: (0, 0, 0),
            orig_a: 255,
            r: 0,
            g: 0,
            b: 0,
            a: 255,
            hex_input: "#000000".to_owned(),
        }
    }
}

impl ColorPickerState {
    /// Returns the formatted color literal preserving the original Typst or CSS/code syntax style.
    #[must_use]
    pub fn formatted_literal(&self) -> String {
        crate::color_swatches::format_universal_color_literal(
            &self.original_literal,
            self.r,
            self.g,
            self.b,
            self.a,
        )
    }

    /// Returns the active selected color as NSH [`Hsla`] for `nsh_full_picker`.
    #[must_use]
    pub fn hsla(&self) -> Hsla {
        crate::color_picker_ui::hsla_from_rgba8(self.r, self.g, self.b, self.a)
    }

    /// Updates `(r, g, b, a)` and `hex_input` from an NSH [`Hsla`] picker change event.
    pub fn set_hsla(&mut self, next: Hsla) {
        let (r, g, b, a) = crate::color_picker_ui::rgba8_from_hsla(next);
        self.set_rgba(r, g, b, a);
    }

    /// Parses `#rrggbb` or `rrggbb` (or 8-digit `#rrggbbaa`) and updates channels when valid.
    pub fn apply_hex_text(&mut self, raw: &str) {
        self.hex_input = raw.to_owned();
        let trimmed = raw.trim().trim_start_matches('#');
        if trimmed.len() == 6
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&trimmed[0..2], 16),
                u8::from_str_radix(&trimmed[2..4], 16),
                u8::from_str_radix(&trimmed[4..6], 16),
            )
        {
            self.r = r;
            self.g = g;
            self.b = b;
        } else if trimmed.len() == 8
            && let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
                u8::from_str_radix(&trimmed[0..2], 16),
                u8::from_str_radix(&trimmed[2..4], 16),
                u8::from_str_radix(&trimmed[4..6], 16),
                u8::from_str_radix(&trimmed[6..8], 16),
            )
        {
            self.r = r;
            self.g = g;
            self.b = b;
            self.a = a;
        }
    }

    /// Sets opaque `(r, g, b)` and synchronizes `hex_input`.
    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8) {
        self.set_rgba(r, g, b, self.a);
    }

    /// Sets `(r, g, b, a)` and synchronizes `hex_input`.
    pub fn set_rgba(&mut self, r: u8, g: u8, b: u8, a: u8) {
        self.r = r;
        self.g = g;
        self.b = b;
        self.a = a;
        self.hex_input = if a == u8::MAX {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        };
    }
}

/// Interactive Full NSH Color Picker popover editing Typst (`rgb`, `luma`,
/// `oklch`) and universal (`#hex`, `rgb`, `rgba`, `hsl`, `hsla`) color literals in-place with a
/// 2D Saturation x Brightness area, rainbow Hue slider, checkerboard Alpha slider,
/// `HEX | RGB | HSL | HSB` mode tabs, direct channel inputs, and curated preset swatches.
pub(crate) fn color_picker_popover_view(
    state: Signal<ColorPickerState>,
    on_apply: impl Fn(usize, usize, String) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    bind_escape_close(on_close);
    let snap = state.get_untracked();
    let left_x = snap.x.clamp(24.0, 960.0);
    let top_y = snap.y.clamp(48.0, 260.0);

    let commit = move || {
        let (bs, be, replacement) =
            state.with_untracked(|s| (s.byte_start, s.byte_end, s.formatted_literal()));
        on_apply(bs, be, replacement);
    };

    let preset_swatches = move || {
        let mut grid = view().flex_col().gap(px(4.0)).pt(px(2.0));
        for chunk in COLOR_PICKER_SWATCHES.chunks(8) {
            let mut row = view().flex_row().gap(px(4.0));
            for &(name, r, g, b) in chunk {
                let swatch_hsla = crate::color_picker_ui::hsla_from_rgba8(r, g, b, 255);
                let is_selected = move || state.with(|s| s.r == r && s.g == g && s.b == b);
                row = row.child(
                    button()
                        .accessibility_label(format!("Select {name} (#{r:02x}{g:02x}{b:02x})"))
                        .tooltip(bar_tooltip(format!("{name} (#{r:02x}{g:02x}{b:02x})")))
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            state.update(|s| s.set_rgba(r, g, b, 255));
                        })
                        .flex_1()
                        .h(px(22.0))
                        .rounded(px(5.0))
                        .border_curve(BorderCurve::Continuous)
                        .bg(swatch_hsla)
                        .border_1()
                        .border_color(move || {
                            if is_selected() {
                                theme().primary
                            } else {
                                theme().border
                            }
                        })
                        .hover(|s| s.opacity(0.86))
                        .active(|s| s.opacity(0.80))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring)),
                );
            }
            grid = grid.child(row);
        }
        grid.into_element()
    };

    let picker_body = crate::color_picker_ui::nsh_full_picker(
        crate::color_picker_ui::FullPickerConfig {
            area_height: 136.0,
            show_alpha: true,
        },
        move || state.with(ColorPickerState::hsla),
        move |next_hsla| {
            state.update(|s| s.set_hsla(next_hsla));
        },
        preset_swatches,
    );

    view()
        .test_id("typst-color-picker-popover")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .child(dismiss_backdrop("Dismiss Color Picker", on_close))
        .child(
            view()
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .w(px(332.0))
                .p_3()
                .gap_2p5()
                .rounded(px(12.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                // Header: before/after swatch chip + live formatted literal preview + Esc
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .overflow_hidden()
                                .rounded(px(5.0))
                                .border_1()
                                .border_color(move || theme().border)
                                .child(view().w(px(16.0)).h(px(20.0)).bg(move || {
                                    state.with(|s| {
                                        crate::color_picker_ui::hsla_from_rgba8(
                                            s.orig_rgb.0,
                                            s.orig_rgb.1,
                                            s.orig_rgb.2,
                                            s.orig_a,
                                        )
                                    })
                                }))
                                .child(
                                    view()
                                        .w(px(20.0))
                                        .h(px(20.0))
                                        .bg(move || state.with(ColorPickerState::hsla)),
                                ),
                        )
                        .child(
                            text(move || state.with(ColorPickerState::formatted_literal))
                                .text_xs()
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground)
                                .truncate()
                                .flex_1(),
                        )
                        .child(
                            button()
                                .accessibility_label("Revert to original color")
                                .tooltip(bar_tooltip("Revert to original color"))
                                .cursor(Cursor::Pointer)
                                .on_press(move || {
                                    state.update(|s| {
                                        let (r, g, b) = s.orig_rgb;
                                        let a = s.orig_a;
                                        s.set_rgba(r, g, b, a);
                                    });
                                })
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
                                    text("Reset")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                // Full NSH Color Picker (2D ColorArea + Hue + Alpha + HEX/RGB/HSL/HSB + Presets)
                .child(picker_body)
                // Footer: Cancel + Apply
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .pt(px(4.0))
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(close_action_button("Cancel", "Cancel (Esc)", on_close))
                        .child(action_button("Apply", ButtonVariant::Primary, commit)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_modal_state_builds_validated_options_and_format() {
        let state = ExportModalState {
            open: true,
            action: TypstExportAction::Png,
            pages: " 1-3, 5 ".to_owned(),
            ppi: 300,
            transparent_bg: true,
            merged: true,
            merged_gap: "10pt".to_owned(),
            pdf_tagged: false,
        };
        let opts = state.to_export_options();
        assert_eq!(opts.pages.as_deref(), Some("1-3, 5"));
        assert_eq!(opts.ppi, Some(300));
        assert!(opts.transparent_bg);
        assert!(opts.merged);
        assert_eq!(opts.merged_gap.as_deref(), Some("10pt"));
        assert_eq!(opts.pdf_tags, None);
        assert_eq!(
            state.to_export_format(),
            ExportFormat::Png {
                ppi: 300,
                merged: true
            }
        );

        let pdf_state = ExportModalState {
            action: TypstExportAction::PdfUa1,
            pdf_tagged: false,
            ..ExportModalState::default()
        };
        assert_eq!(pdf_state.to_export_options().pdf_tags, Some(false));
    }

    #[test]
    fn matrix_modal_strips_snippet_tabstops_for_clean_typst_preview() {
        let state = MatrixModalState {
            open: true,
            rows: 2,
            cols: 2,
        };
        assert_eq!(state.preview_typst(), "mat(\n  0, 0;\n  0, 0\n)");
    }

    #[test]
    fn rgba_hex_formats_opaque_and_translucent_colors() {
        assert_eq!(format_rgba_hex(1.0, 0.0, 0.5, 1.0), "#FF0080");
        assert_eq!(format_rgba_hex(0.0, 0.0, 0.0, 0.5), "#00000080");
    }

    #[test]
    fn asset_preview_detects_supported_extensions_and_gif_header() {
        assert!(is_previewable_asset_path(Path::new("assets/figure.png")));
        assert!(is_previewable_asset_path(Path::new("fonts/Inter.otf")));
        assert!(!is_previewable_asset_path(Path::new("main.typ")));

        let gif = b"GIF89a\x40\x01\xF0\x00";
        assert_eq!(read_gif_dimensions(gif), Some((320, 240)));
    }

    #[test]
    fn color_picker_preserves_rgb_luma_and_oklch_formats() {
        let mut st = ColorPickerState {
            original_literal: "rgb(\"#2563eb\")".to_owned(),
            ..Default::default()
        };
        st.apply_hex_text("#10b981");
        assert_eq!((st.r, st.g, st.b), (0x10, 0xb9, 0x81));
        assert_eq!(st.formatted_literal(), "rgb(\"#10b981\")");

        st.original_literal = "rgb(10, 20, 30)".to_owned();
        assert_eq!(st.formatted_literal(), "rgb(16, 185, 129)");

        st.original_literal = "luma(50%)".to_owned();
        assert!(st.formatted_literal().starts_with("luma("));
        assert!(st.formatted_literal().ends_with("%)"));

        st.original_literal = "oklch(60%, 0.15, 220deg)".to_owned();
        assert!(st.formatted_literal().starts_with("oklch("));
        assert!(st.formatted_literal().ends_with("deg)"));
    }
}
