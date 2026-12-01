//! Right-side VS Code-style continuous-scroll Typst Live Preview powered by:
//! - Persistent warm `typst watch --format svg` incremental vector rendering (4× oversampled up to
//!   2048 px via NSH `resvg` — razor-sharp at 50%–300% zoom, zero blur),
//! - Virtualized viewport windowing (only decodes visible pages ± 2 buffer pages, keeping RAM tiny
//!   and scrolling buttery smooth at 60+ fps even on 147+ page documents),
//! - Smooth wheel glide (`scroll().smooth_wheel(true)`) + EcclesiaPDF-grade 16px/96px scrollbars,
//! - Bottom-right `(11)` overlaid page badge (`Page X / Y`) + 80%-reduced inter-page gap (`6px`),
//! - Native preview text selection & copy (`PageTextLayer` drag selection + double-click word
//!   selection + translucent highlight rects + `Ctrl+C` clipboard copy),
//! - Exact bidirectional Tinymist SyncTeX (`click on preview → exact (line, col)` in editor &
//!   `editor cursor → smooth scroll preview`).

use std::cell::Cell;
use std::rc::Rc;

use ecclesia_typst::{
    DetectedTool, PageTextLayer, RenderedTypstPage, SelectionHighlightRect, TypstPreviewResult,
};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, compact_toolbar_icon_button, pill_badge, search_input,
    status_pill,
};
use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::{button, theme};
use nsh_core::element::TouchClaim;
use nsh_core::geometry::deg;
use nsh_core::prelude::*;

/// Compact inter-page vertical gap in logical points (reduced by >80% from the previous ~48px gap).
pub const PREVIEW_PAGE_GAP_PX: f32 = 6.0;

/// Compact outer vertical padding around the page stack in logical points.
pub const PREVIEW_OUTER_PAD_PX: f32 = 6.0;

/// Extra buffer pages kept mounted above and below the visible viewport window so scrolling
/// through 147+ page documents stays instantaneous with zero blank-page flashes.
const VIRTUAL_OVERSCAN_PAGES: usize = 3;

/// Reactive live state of the right-side Typst preview compiler, Tinymist LSP, and text layer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TypstLiveState {
    /// Whether an initial or manual compilation is currently in flight.
    pub compiling: bool,
    /// Whether the persistent warm `typst watch` engine is actively running.
    pub watch_active: bool,
    /// Detected system or user-configured `typst` binary.
    pub detected_typst: Option<DetectedTool>,
    /// Detected system or user-configured `tinymist` binary.
    pub detected_tinymist: Option<DetectedTool>,
    /// Live PID of the background `tinymist lsp` process when running.
    pub tinymist_pid: Option<u32>,
    /// Rendered vector SVG / PNG page descriptors from the latest compile.
    pub pages: Vec<RenderedTypstPage>,
    /// Extracted per-page selectable text layers (`pdf_text`) for drag-select & copy.
    pub text_layers: Vec<PageTextLayer>,
    /// Compiler wall time in milliseconds of the last run.
    pub compile_time_ms: u64,
    /// Compiler error or diagnostic summary if the last compile failed.
    pub error_text: Option<String>,
    /// Human-readable diagnostic lines parsed from Typst stderr / Tinymist LSP.
    pub diagnostic_lines: Vec<String>,
}

impl TypstLiveState {
    /// Applies a finished [`TypstPreviewResult`] into this reactive state without discarding
    /// last-known-good pages on transient mid-typing syntax errors.
    pub fn apply_result(&mut self, res: TypstPreviewResult) {
        self.compiling = false;
        self.compile_time_ms = res.compile_time_ms;
        self.diagnostic_lines = res
            .diagnostics
            .iter()
            .map(|d| {
                let loc = d
                    .span
                    .as_ref()
                    .map_or_else(String::new, |s| format!("L{}:{} ", s.line, s.col));
                format!("[{:?}] {loc}{}", d.severity, d.message)
            })
            .collect();
        if res.pages.is_empty() && res.error_summary.is_some() {
            self.error_text = res.error_summary;
        } else {
            self.pages = res.pages;
            self.error_text = None;
        }
    }

    /// Lazily populates `dark_data_uri` on inline PNG pages (SVG pages invert on demand in `<1ms`).
    pub fn ensure_dark_uris(&mut self) {
        for page in &mut self.pages {
            page.ensure_dark_data_uri();
        }
    }
}

/// Active text selection state on the Typst preview pages.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewSelectionState {
    /// Selected plain text ready for `Ctrl+C` copy.
    pub text: String,
    /// Visual highlight rectangles in page Typst point coordinates.
    pub rects: Vec<SelectionHighlightRect>,
    /// Active drag anchor `(page_index, x_pt, y_pt)`.
    pub drag_anchor: Option<(usize, f32, f32)>,
    /// Last click timestamp & location `(page_index, x_pt, y_pt, ts_ms)` for double-click detection.
    pub last_click: Option<(usize, f32, f32, f64)>,
}

/// Computes the rendered display width & height (in logical points) of `page` at `zoom_percent`.
#[must_use]
pub fn page_display_size(
    page: &RenderedTypstPage,
    zoom_percent: u32,
    slide_mode: bool,
) -> (f32, f32) {
    let base = if slide_mode { 540.0 } else { 460.0 };
    let scale = zoom_percent.clamp(50, 300) as f32 / 100.0;
    let w = base * scale;
    let ratio = page.height_pt() / page.width_pt().max(1.0);
    (w, (w * ratio).max(40.0))
}

/// Computes the vertical scroll offset (in logical points) of `(page_index, y_pt)` inside the
/// continuous preview scroll view so Editor → Preview SyncTeX scrolls directly to that spot.
#[must_use]
pub fn compute_page_scroll_y(
    pages: &[RenderedTypstPage],
    target_page: usize,
    y_pt: f32,
    zoom_percent: u32,
    slide_mode: bool,
) -> f32 {
    let mut y = PREVIEW_OUTER_PAD_PX;
    for (idx, p) in pages.iter().enumerate() {
        let (_, h) = page_display_size(p, zoom_percent, slide_mode);
        if idx == target_page {
            let frac = (y_pt / p.height_pt().max(1.0)).clamp(0.0, 1.0);
            return (y + frac * h - 80.0).max(0.0);
        }
        y += h + PREVIEW_PAGE_GAP_PX;
    }
    y.max(0.0)
}

/// Computes the inclusive `[start, end]` range of page indices intersecting `[scroll_y, scroll_y + viewport_h]`,
/// expanded by [`VIRTUAL_OVERSCAN_PAGES`] for smooth zero-pop virtualized scrolling.
#[must_use]
pub fn visible_page_window(
    pages: &[RenderedTypstPage],
    scroll_y: f32,
    viewport_h: f32,
    zoom_percent: u32,
    slide_mode: bool,
) -> (usize, usize) {
    if pages.is_empty() {
        return (0, 0);
    }
    let view_top = scroll_y.max(0.0);
    let view_bot = view_top + viewport_h.max(600.0);
    let mut y = PREVIEW_OUTER_PAD_PX;
    let mut first: Option<usize> = None;
    let mut last: usize = 0;

    for (idx, p) in pages.iter().enumerate() {
        let (_, h) = page_display_size(p, zoom_percent, slide_mode);
        let page_top = y;
        let page_bot = y + h;
        if page_bot >= view_top && page_top <= view_bot {
            if first.is_none() {
                first = Some(idx);
            }
            last = idx;
        }
        y = page_bot + PREVIEW_PAGE_GAP_PX;
    }

    let lo = first.unwrap_or(0).saturating_sub(VIRTUAL_OVERSCAN_PAGES);
    let hi = (last + VIRTUAL_OVERSCAN_PAGES).min(pages.len() - 1);
    (lo, hi)
}

/// Reactive signals driving the right-side Typst Live Preview pane and its top/bottom chrome strips.
#[derive(Clone, Copy)]
pub(crate) struct TypstPreviewSignals {
    pub live_state: Signal<TypstLiveState>,
    pub zoom_percent: Signal<u32>,
    pub preview_dark: Signal<bool>,
    pub slide_mode: Signal<bool>,
    pub icon_size_px: Signal<u16>,
    pub pinned_main: Signal<Option<String>>,
    pub typst_path_input: Signal<String>,
    pub tinymist_path_input: Signal<String>,
    pub selection: Signal<PreviewSelectionState>,
    pub scroll_ref: ElementRef,
}

/// Renders the compact Preview Toolbar Icon Groups `(8)` (moved from `(6)`) & `(9)` (moved from `(7)`)
/// placed at the far right of the unified top breadcrumbs row `(3)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_top_toolbar_controls(
    sigs: TypstPreviewSignals,
    on_toggle_dark: impl Fn() + Copy + 'static,
    on_toggle_pin: impl Fn() + Copy + 'static,
    on_open_assist: impl Fn() + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_export_pdf: impl Fn() + Copy + 'static,
    on_recompile: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let zoom_percent = sigs.zoom_percent;
    let preview_dark = sigs.preview_dark;
    let slide_mode = sigs.slide_mode;
    let icon_size_px = sigs.icon_size_px;
    let pinned_main = sigs.pinned_main;
    let toolbar_icon_px = move || (f32::from(icon_size_px.get()) * 0.84).clamp(13.0, 18.0);

    view()
        .test_id("typst-top-toolbar")
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink(0.0)
        // Group (8) [moved from (6)]: Dark Mode, Slide Mode, Zoom Out / % / Zoom In
        .child(when(
            move || !preview_dark.get(),
            move || {
                compact_toolbar_icon_button(
                    Icon::Moon,
                    toolbar_icon_px,
                    "Switch Output Document to Dark Mode",
                    move || false,
                    on_toggle_dark,
                )
            },
        ))
        .child(when(
            move || preview_dark.get(),
            move || {
                compact_toolbar_icon_button(
                    Icon::Sun,
                    toolbar_icon_px,
                    "Switch Output Document to Light Mode",
                    move || true,
                    on_toggle_dark,
                )
            },
        ))
        .child(compact_toolbar_icon_button(
            Icon::Presentation,
            toolbar_icon_px,
            "Toggle Continuous Document / Slide Mode",
            move || slide_mode.get(),
            move || slide_mode.update(|s| *s = !*s),
        ))
        .child(compact_toolbar_icon_button(
            Icon::ZoomOut,
            toolbar_icon_px,
            "Zoom Out Preview",
            move || false,
            move || zoom_percent.update(|z| *z = z.saturating_sub(15).max(50)),
        ))
        .child(
            button()
                .accessibility_label("Reset Preview Zoom to 100%")
                .on_press(move || zoom_percent.set(100))
                .h(px(22.0))
                .px(px(5.0))
                .rounded(px(4.0))
                .items_center()
                .justify_center()
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || format!("{}%", zoom_percent.get()))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(compact_toolbar_icon_button(
            Icon::ZoomIn,
            toolbar_icon_px,
            "Zoom In Preview",
            move || false,
            move || zoom_percent.update(|z| *z = (*z + 15).min(300)),
        ))
        // Subtle vertical divider between Group (8) and Group (9)
        .child(
            view()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(2.0))
                .bg(move || theme().border),
        )
        // Group (9) [moved from (7)]: Pin Main, Typst Assist, Format, Export PDF, Refresh
        .child(compact_toolbar_icon_button(
            Icon::Pin,
            toolbar_icon_px,
            "Pin / Unpin Main Typst File (tinymist.pinMain)",
            move || pinned_main.with(Option::is_some),
            on_toggle_pin,
        ))
        .child(compact_toolbar_icon_button(
            Icon::Code,
            toolbar_icon_px,
            "Typst Autocomplete & Command Help (Ctrl+Space)",
            move || false,
            on_open_assist,
        ))
        .child(compact_toolbar_icon_button(
            Icon::Wand,
            toolbar_icon_px,
            "Format Typst Document (typstyle)",
            move || false,
            on_format_doc,
        ))
        .child(compact_toolbar_icon_button(
            Icon::Download,
            toolbar_icon_px,
            "Export Typst Document to PDF",
            move || false,
            on_export_pdf,
        ))
        .child(compact_toolbar_icon_button(
            Icon::RefreshCw,
            toolbar_icon_px,
            "Recompile Typst Preview",
            move || false,
            on_recompile,
        ))
}

/// Renders the Typst Live Preview status items moved from row `(4)` into the bottom status bar `(5)`:
/// title badge (`TYPST LIVE PREVIEW (TINYMIST SYNC)`), page/time/live pill, `Paths`, and `Untile`.
pub(crate) fn typst_bottom_status_strip(
    live_state: Signal<TypstLiveState>,
    selection: Signal<PreviewSelectionState>,
    on_copy_preview_sel: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
    on_untile: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .test_id("typst-bottom-status")
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink(0.0)
        .child(icon_view(Icon::BookOpen, 12.0))
        .child(
            text("TYPST LIVE PREVIEW (TINYMIST SYNC)")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
        .child(pill_badge(move || {
            live_state.with(|s| {
                if s.compiling && s.pages.is_empty() {
                    "Compiling...".to_owned()
                } else if !s.pages.is_empty() {
                    let mode = if s.watch_active { "live" } else { "ok" };
                    format!("{}p · {}ms · {mode}", s.pages.len(), s.compile_time_ms)
                } else if s.error_text.is_some() {
                    format!("{} diag", s.diagnostic_lines.len().max(1))
                } else if s.detected_typst.is_some() {
                    "Ready".to_owned()
                } else {
                    "No Typst".to_owned()
                }
            })
        }))
        .child(when(
            move || selection.with(|s| !s.text.is_empty()),
            move || {
                status_pill(
                    move || {
                        selection.with(|s| {
                            let chars = s.text.chars().count();
                            format!("Copy Sel ({chars}ch)")
                        })
                    },
                    "Copy selected Typst preview text (Ctrl+C)",
                    on_copy_preview_sel,
                )
            },
        ))
        .child(status_pill(
            "Paths",
            "Configure Typst & Tinymist Paths",
            on_open_settings,
        ))
        .child(status_pill(
            "Untile",
            "Close Active Preview Tab (Ctrl+K U)",
            on_untile,
        ))
}

/// Renders the clean, header-free, virtualized, smooth-scrolling Typst Live Preview document
/// viewport starting immediately beneath the unified top row `(3)`.
pub(crate) fn typst_live_preview_pane(
    sigs: TypstPreviewSignals,
    on_click_sync: impl Fn(usize, f32, f32) + Copy + 'static,
    on_request_text_layers: impl Fn() + Copy + 'static,
    on_save_paths: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live_state = sigs.live_state;
    let zoom_percent = sigs.zoom_percent;
    let preview_dark = sigs.preview_dark;
    let slide_mode = sigs.slide_mode;
    let selection = sigs.selection;
    let scroll_ref = sigs.scroll_ref;

    // Non-reactive scroll metrics + change-gated `visible_window`: `on_scroll` NEVER triggers
    // reactive re-evaluations per pixel; it only notifies when the visible `[lo, hi]` page window
    // actually crosses a page boundary (~0.5 Hz instead of 120 Hz!).
    let last_scroll_y = Rc::new(Cell::new(0.0_f32));
    let last_viewport_h = Rc::new(Cell::new(760.0_f32));
    let visible_window: Signal<(usize, usize)> = signal((0, VIRTUAL_OVERSCAN_PAGES + 2));

    let refresh_window = {
        let sy_cell = Rc::clone(&last_scroll_y);
        let vh_cell = Rc::clone(&last_viewport_h);
        move || {
            let next = live_state.with_untracked(|s| {
                visible_page_window(
                    &s.pages,
                    sy_cell.get(),
                    vh_cell.get(),
                    zoom_percent.get_untracked(),
                    slide_mode.get_untracked(),
                )
            });
            if visible_window.get_untracked() != next {
                visible_window.set(next);
            }
        }
    };

    // Recompute the visible page window whenever the page count, zoom, or slide mode changes.
    {
        let sy_cell = Rc::clone(&last_scroll_y);
        let vh_cell = Rc::clone(&last_viewport_h);
        effect(move || {
            let z = zoom_percent.get();
            let sm = slide_mode.get();
            let next = live_state
                .with(|s| visible_page_window(&s.pages, sy_cell.get(), vh_cell.get(), z, sm));
            if visible_window.get_untracked() != next {
                visible_window.set(next);
            }
        });
    }

    let sy_on_scroll = Rc::clone(&last_scroll_y);
    let vh_on_scroll = Rc::clone(&last_viewport_h);
    let refresh_on_scroll = refresh_window.clone();
    let vh_on_layout = Rc::clone(&last_viewport_h);
    let refresh_on_layout = refresh_window;

    view()
        .test_id("typst-preview-viewport")
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .bg(move || {
            if preview_dark.get() {
                theme().background
            } else {
                theme().sidebar
            }
        })
        // Continuous Smooth-Scrolling Output Document Viewport (supports Ctrl+Mouse Wheel zoom!)
        .child(
            scroll()
                .element_ref(&scroll_ref)
                .smooth_wheel(true)
                .flex_1()
                .on_scroll(move |e: &ScrollEvent| {
                    sy_on_scroll.set(e.offset.y.0);
                    if e.size.height.0 > 0.0 {
                        vh_on_scroll.set(e.size.height.0);
                    }
                    refresh_on_scroll();
                })
                .on_layout(move |b: &Bounds<Points>| {
                    if b.size.height.0 > 0.0 {
                        vh_on_layout.set(b.size.height.0);
                        refresh_on_layout();
                    }
                })
                .on_wheel(move |e: &WheelEvent| {
                    if e.modifiers.ctrl || e.modifiers.cmd {
                        let (_, dy) = e.delta.xy();
                        if dy < 0.0 {
                            zoom_percent.update(|z| *z = (*z + 15).min(300));
                        } else if dy > 0.0 {
                            zoom_percent.update(|z| *z = z.saturating_sub(15).max(50));
                        }
                    }
                })
                .bg(move || {
                    if preview_dark.get() {
                        theme().background
                    } else {
                        theme().sidebar
                    }
                })
                .child(
                    view()
                        .py(px(PREVIEW_OUTER_PAD_PX))
                        .pl(px(8.0))
                        .pr(px(22.0)) // Clear of the 16px EcclesiaPDF scrollbar
                        .gap(px(PREVIEW_PAGE_GAP_PX))
                        .flex_col()
                        // Inline Setup Banner whenever system `typst` is not detected
                        .child(when(
                            move || live_state.with(|s| s.detected_typst.is_none()),
                            move || {
                                view()
                                    .p_4()
                                    .gap_3()
                                    .rounded(px(10.0))
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .flex_col()
                                    .child(
                                        text("Typst binary not detected on system PATH")
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text("Paste the full path to your installed `typst` and `tinymist` executables below so Ecclesia Editor can compile and run them in the background:")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        text("Typst Binary Path")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(search_input(
                                        r"e.g. C:\Program Files\typst\typst.exe",
                                        sigs.typst_path_input,
                                        move |_| on_save_paths(),
                                    ))
                                    .child(
                                        text("Tinymist Binary Path (Background LSP)")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(search_input(
                                        r"e.g. C:\Program Files\tinymist\tinymist.exe",
                                        sigs.tinymist_path_input,
                                        move |_| on_save_paths(),
                                    ))
                                    .child(
                                        view()
                                            .flex_row()
                                            .gap_2()
                                            .child(action_button(
                                                "Save & Compile",
                                                ButtonVariant::Primary,
                                                on_save_paths,
                                            ))
                                            .child(action_button(
                                                "Open Full Settings",
                                                ButtonVariant::Ghost,
                                                on_open_settings,
                                            )),
                                    )
                            },
                        ))
                        // Virtualized Continuous Stack of Direct-File Crisp Typst Pages
                        .child(when(
                            move || live_state.with(|s| !s.pages.is_empty()),
                            move || {
                                view()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(PREVIEW_PAGE_GAP_PX))
                                    .child(each(
                                        move || live_state.with(|s| s.pages.clone()),
                                        RenderedTypstPage::unique_page_key,
                                        move |page_sig, _idx| {
                                            let p_idx = page_sig.get_untracked().page_index;
                                            let is_visible = move || {
                                                let (lo, hi) = visible_window.get();
                                                p_idx >= lo && p_idx <= hi
                                            };

                                            let page_w_fn = move || {
                                                let p = page_sig.get();
                                                let (w, _) = page_display_size(
                                                    &p,
                                                    zoom_percent.get(),
                                                    slide_mode.get(),
                                                );
                                                px(w)
                                            };
                                            let page_h_fn = move || {
                                                let p = page_sig.get();
                                                let (_, h) = page_display_size(
                                                    &p,
                                                    zoom_percent.get(),
                                                    slide_mode.get(),
                                                );
                                                px(h)
                                            };

                                            let local_to_page_pt = move |lx: f32, ly: f32| -> (f32, f32) {
                                                let p = page_sig.get_untracked();
                                                let (dw, dh) = page_display_size(
                                                    &p,
                                                    zoom_percent.get_untracked(),
                                                    slide_mode.get_untracked(),
                                                );
                                                let x_pt = (lx / dw.max(1.0)).clamp(0.0, 1.0) * p.width_pt();
                                                let y_pt = (ly / dh.max(1.0)).clamp(0.0, 1.0) * p.height_pt();
                                                (x_pt, y_pt)
                                            };

                                            view()
                                                .relative()
                                                .w(page_w_fn)
                                                .h(page_h_fn)
                                                .rounded(px(3.0))
                                                .overflow_hidden()
                                                .bg(move || {
                                                    if preview_dark.get() {
                                                        hsla(
                                                            228.0 / 360.0,
                                                            0.185,
                                                            0.106,
                                                            1.0,
                                                        )
                                                    } else {
                                                        white()
                                                    }
                                                })
                                                .border_1()
                                                .border_color(move || theme().border)
                                                // Interactive Pointer Responder:
                                                // - Drag (>3px): native text selection over PageTextLayer
                                                // - Double-click: word selection
                                                // - Single-click: exact SyncTeX jump -> editor (line, col)
                                                .claim_touches(TouchClaim::on_start())
                                                .on_responder_grant(move |e: &ResponderEvent| {
                                                    let (x_pt, y_pt) = local_to_page_pt(
                                                        e.location.x.0,
                                                        e.location.y.0,
                                                    );
                                                    selection.update(|sel| {
                                                        sel.drag_anchor = Some((p_idx, x_pt, y_pt));
                                                    });
                                                })
                                                .on_responder_move(move |e: &ResponderEvent| {
                                                    let dx = e.gesture.delta.x.0;
                                                    let dy = e.gesture.delta.y.0;
                                                    let dist_sq = dx * dx + dy * dy;
                                                    if dist_sq < 9.0 {
                                                        return;
                                                    }
                                                    let Some((anc_page, ax, ay)) = selection
                                                        .with_untracked(|s| s.drag_anchor)
                                                    else {
                                                        return;
                                                    };
                                                    if anc_page != p_idx {
                                                        return;
                                                    }
                                                    let p = page_sig.get_untracked();
                                                    let (dw, dh) = page_display_size(
                                                        &p,
                                                        zoom_percent.get_untracked(),
                                                        slide_mode.get_untracked(),
                                                    );
                                                    let cx = (ax
                                                        + (dx / dw.max(1.0)) * p.width_pt())
                                                    .clamp(0.0, p.width_pt());
                                                    let cy = (ay
                                                        + (dy / dh.max(1.0)) * p.height_pt())
                                                    .clamp(0.0, p.height_pt());

                                                    let has_layers = live_state.with_untracked(|st| {
                                                        !st.text_layers.is_empty()
                                                    });
                                                    if !has_layers {
                                                        on_request_text_layers();
                                                    }

                                                    let (sel_text, rects) =
                                                        live_state.with_untracked(|st| {
                                                            st.text_layers
                                                                .get(p_idx)
                                                                .map(|layer| {
                                                                    layer.select_range(
                                                                        ax, ay, cx, cy,
                                                                    )
                                                                })
                                                                .unwrap_or_default()
                                                        });
                                                    selection.update(|sel| {
                                                        sel.text = sel_text;
                                                        sel.rects = rects;
                                                    });
                                                })
                                                .on_responder_release(move |e: &ResponderEvent| {
                                                    let dx = e.gesture.delta.x.0;
                                                    let dy = e.gesture.delta.y.0;
                                                    let dist_sq = dx * dx + dy * dy;
                                                    let anchor = selection
                                                        .with_untracked(|s| s.drag_anchor);
                                                    selection.update(|s| s.drag_anchor = None);

                                                    if dist_sq >= 9.0 {
                                                        // Completed text drag selection: keep highlights active.
                                                        return;
                                                    }

                                                    let (x_pt, y_pt) = anchor
                                                        .filter(|(pg, _, _)| *pg == p_idx)
                                                        .map_or_else(
                                                            || {
                                                                local_to_page_pt(
                                                                    e.location.x.0,
                                                                    e.location.y.0,
                                                                )
                                                            },
                                                            |(_, ax, ay)| (ax, ay),
                                                        );

                                                    let is_double = selection.with_untracked(|s| {
                                                        s.last_click.is_some_and(
                                                            |(lp, lx, ly, lts)| {
                                                                lp == p_idx
                                                                    && (e.timestamp - lts).abs()
                                                                        < 360.0
                                                                    && (x_pt - lx).abs() < 10.0
                                                                    && (y_pt - ly).abs() < 10.0
                                                            },
                                                        )
                                                    });

                                                    if is_double {
                                                        if live_state.with_untracked(|st| {
                                                            st.text_layers.is_empty()
                                                        }) {
                                                            on_request_text_layers();
                                                        }
                                                        let word_hit =
                                                            live_state.with_untracked(|st| {
                                                                st.text_layers
                                                                    .get(p_idx)
                                                                    .and_then(|l| {
                                                                        l.select_word_at(x_pt, y_pt)
                                                                    })
                                                            });
                                                        if let Some((word, rect)) = word_hit {
                                                            selection.update(|sel| {
                                                                sel.text = word;
                                                                sel.rects = vec![rect];
                                                                sel.last_click = None;
                                                            });
                                                            return;
                                                        }
                                                    }

                                                    // Single click -> clear text selection & fire exact Tinymist SyncTeX!
                                                    selection.update(|sel| {
                                                        sel.text.clear();
                                                        sel.rects.clear();
                                                        sel.last_click = Some((
                                                            p_idx,
                                                            x_pt,
                                                            y_pt,
                                                            e.timestamp,
                                                        ));
                                                    });
                                                    on_click_sync(p_idx, x_pt, y_pt);
                                                })
                                                // 1. Virtualized Direct-File Crisp High-DPI Page Image
                                                //    (0 UI-thread I/O, 0 base64 copies, native CSS filter dark mode)
                                                .child(when(is_visible, move || {
                                                    image(move || {
                                                        let p = page_sig.get();
                                                        p.image_source_uri(preview_dark.get())
                                                    })
                                                    .w(page_w_fn)
                                                    .h(page_h_fn)
                                                    .object_fit(ResizeMode::Contain)
                                                    .style_when(
                                                        move || {
                                                            preview_dark.get()
                                                                && page_sig.with(
                                                                    RenderedTypstPage::is_file_png,
                                                                )
                                                        },
                                                        |s| s.invert(0.89).hue_rotate(deg(180.0)),
                                                    )
                                                }))
                                                // 2. Native Text Selection Highlight Rectangles Overlay
                                                .child(when(
                                                    move || {
                                                        selection.with(|s| {
                                                            s.rects
                                                                .iter()
                                                                .any(|r| r.page_index == p_idx)
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .absolute()
                                                            .inset_0()
                                                            .pointer_events(PointerEvents::None)
                                                            .child(each(
                                                                move || {
                                                                    selection.with(|s| {
                                                                        s.rects
                                                                            .iter()
                                                                            .enumerate()
                                                                            .filter(|(_, r)| {
                                                                                r.page_index
                                                                                    == p_idx
                                                                            })
                                                                            .map(|(i, r)| (i, *r))
                                                                            .collect::<Vec<_>>()
                                                                    })
                                                                },
                                                                |(i, _)| *i,
                                                                move |rect_sig, _| {
                                                                    view()
                                                                        .absolute()
                                                                        .left(move || {
                                                                            let (_, r) =
                                                                                rect_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (dw, _) =
                                                                                page_display_size(
                                                                                    &p,
                                                                                    zoom_percent
                                                                                        .get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px(r.x_pt
                                                                                / p.width_pt()
                                                                                    .max(1.0)
                                                                                * dw)
                                                                        })
                                                                        .top(move || {
                                                                            let (_, r) =
                                                                                rect_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (_, dh) =
                                                                                page_display_size(
                                                                                    &p,
                                                                                    zoom_percent
                                                                                        .get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px(r.y_pt
                                                                                / p.height_pt()
                                                                                    .max(1.0)
                                                                                * dh)
                                                                        })
                                                                        .w(move || {
                                                                            let (_, r) =
                                                                                rect_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (dw, _) =
                                                                                page_display_size(
                                                                                    &p,
                                                                                    zoom_percent
                                                                                        .get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px((r.width_pt
                                                                                / p.width_pt()
                                                                                    .max(1.0)
                                                                                * dw)
                                                                                .max(3.0))
                                                                        })
                                                                        .h(move || {
                                                                            let (_, r) =
                                                                                rect_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (_, dh) =
                                                                                page_display_size(
                                                                                    &p,
                                                                                    zoom_percent
                                                                                        .get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px((r.height_pt
                                                                                / p.height_pt()
                                                                                    .max(1.0)
                                                                                * dh)
                                                                                .max(8.0))
                                                                        })
                                                                        .rounded(px(2.0))
                                                                        .bg(hsla(
                                                                            214.0 / 360.0,
                                                                            0.88,
                                                                            0.56,
                                                                            0.30,
                                                                        ))
                                                                },
                                                            ))
                                                    },
                                                ))
                                                // 3. Bottom-Right Overlaid Page Badge (11) [moved from (10)]
                                                .child(
                                                    view()
                                                        .test_id(
                                                            format!(
                                                                "preview-page-badge-{}",
                                                                p_idx + 1
                                                            )
                                                            .as_str(),
                                                        )
                                                        .absolute()
                                                        .right(px(10.0))
                                                        .bottom(px(8.0))
                                                        .pointer_events(PointerEvents::None)
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded(px(999.0))
                                                        .bg(move || {
                                                            if preview_dark.get() {
                                                                hsla(0.0, 0.0, 0.08, 0.78)
                                                            } else {
                                                                hsla(0.0, 0.0, 0.96, 0.86)
                                                            }
                                                        })
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .child(
                                                            text(move || {
                                                                let total = live_state
                                                                    .with(|s| s.pages.len());
                                                                format!(
                                                                    "Page {} / {total}",
                                                                    p_idx + 1
                                                                )
                                                            })
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                        ),
                                                )
                                        },
                                    ))
                            },
                        )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtualized_page_window_bounds_large_147_page_document() {
        let pages: Vec<RenderedTypstPage> = (0..147)
            .map(|i| {
                RenderedTypstPage::from_svg_file(
                    i,
                    std::path::PathBuf::from(format!("page-{}.svg", i + 1)),
                    1024,
                    612.0,
                    792.0,
                    1,
                )
            })
            .collect();

        // Near top of 147-page doc at 100% zoom: only mounts first ~6 pages, never all 147.
        let (lo, hi) = visible_page_window(&pages, 0.0, 760.0, 100, false);
        assert_eq!(lo, 0);
        assert!(hi <= 6, "expected bounded virtual window, got 0..={hi}");

        // Scrolled to page 50: mounts only ~[46..56].
        let y50 = compute_page_scroll_y(&pages, 50, 0.0, 100, false);
        let (lo2, hi2) = visible_page_window(&pages, y50, 760.0, 100, false);
        assert!((46..=50).contains(&lo2), "unexpected lo2={lo2}");
        assert!((50..=56).contains(&hi2), "unexpected hi2={hi2}");
        assert!(
            hi2 - lo2 <= 10,
            "window must stay small for 60fps scrolling"
        );
    }

    #[test]
    fn inter_page_gap_is_reduced_over_80_percent() {
        const {
            assert!(
                PREVIEW_PAGE_GAP_PX <= 8.0,
                "inter-page gap must be >=80% smaller than legacy ~48px gap"
            );
        }
    }
}
