//! Right-side VS Code-style continuous-scroll Typst Live Preview powered by a persistent warm
//! `typst watch` incremental compiler session and live `tinymist lsp` integration.
//!
//! Features zero-flicker in-place page texture updates (preserving continuous scroll position),
//! a one-click Dark Mode / Light Mode output toggle icon (`Icon::Moon` / `Icon::Sun`) backed by
//! hue-preserving luminance inversion, zoom & slide-mode controls, Pin Main, Format, and Export.

use ecclesia_typst::{DetectedTool, RenderedTypstPage, TypstPreviewResult};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, pill_badge, rail_icon_button_sized, search_input,
};
use ecclesia_ui::icons::{Icon, icon_view_sized};
use nsh_base::theme;
use nsh_core::prelude::*;

/// Reactive live state of the right-side Typst preview compiler and Tinymist LSP.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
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
    /// Rendered PNG pages (light + dark variants + natural dimensions) from the latest compile.
    pub pages: Vec<RenderedTypstPage>,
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

    /// Lazily populates `dark_data_uri` on all currently cached rendered pages when Dark Mode is
    /// turned on so toggling Dark Mode is immediate without waiting for a recompile.
    pub fn ensure_dark_uris(&mut self) {
        for page in &mut self.pages {
            page.ensure_dark_data_uri();
        }
    }
}

/// Reactive signals driving the right-side Typst Live Preview pane.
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
}

/// Renders the right-side continuous-scrolling Typst Live Preview pane with an instant Dark Mode
/// icon toggle, zoom controls, Pin Main, Format, Export PDF, and inline missing-binary setup.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_live_preview_pane(
    sigs: TypstPreviewSignals,
    on_toggle_dark: impl Fn() + Copy + 'static,
    on_toggle_pin: impl Fn() + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_export_pdf: impl Fn() + Copy + 'static,
    on_open_assist: impl Fn() + Copy + 'static,
    on_recompile: impl Fn() + Copy + 'static,
    on_save_paths: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
    on_untile: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live_state = sigs.live_state;
    let zoom_percent = sigs.zoom_percent;
    let preview_dark = sigs.preview_dark;
    let slide_mode = sigs.slide_mode;
    let icon_size_px = sigs.icon_size_px;
    let pinned_main = sigs.pinned_main;
    let toolbar_icon_px = move || (f32::from(icon_size_px.get()) * 0.88).clamp(12.0, 24.0);

    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        // Preview Header Row 1: Title, live status badge, Paths & Untile
        .child(
            view()
                .px(px(10.0))
                .py(px(5.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view_sized(Icon::BookOpen, toolbar_icon_px))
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
                .child(view().flex_1())
                .child(action_button("Paths", ButtonVariant::Ghost, on_open_settings))
                .child(action_button("Untile", ButtonVariant::Ghost, on_untile)),
        )
        // Preview Header Row 2: Compact Tinymist Controls (Dark Mode, Slide, Zoom, Pin, Assist, Format, Export, Refresh)
        .child(
            view()
                .px(px(8.0))
                .py(px(3.0))
                .flex_row()
                .items_center()
                .gap_1()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                // Clickable Output Document Dark Mode Icon (Moon -> Dark, Sun -> Light)
                .child(when(
                    move || !preview_dark.get(),
                    move || {
                        rail_icon_button_sized(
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
                        rail_icon_button_sized(
                            Icon::Sun,
                            toolbar_icon_px,
                            "Switch Output Document to Light Mode",
                            move || true,
                            on_toggle_dark,
                        )
                    },
                ))
                // Document vs Slide Layout Toggle
                .child(rail_icon_button_sized(
                    Icon::Presentation,
                    toolbar_icon_px,
                    "Toggle Continuous Document / Slide Mode",
                    move || slide_mode.get(),
                    move || slide_mode.update(|s| *s = !*s),
                ))
                // Zoom Out / Percentage / Zoom In
                .child(rail_icon_button_sized(
                    Icon::ZoomOut,
                    toolbar_icon_px,
                    "Zoom Out Preview",
                    move || false,
                    move || zoom_percent.update(|z| *z = z.saturating_sub(15).max(50)),
                ))
                .child(action_button(
                    move || format!("{}%", zoom_percent.get()),
                    ButtonVariant::Ghost,
                    move || zoom_percent.set(100),
                ))
                .child(rail_icon_button_sized(
                    Icon::ZoomIn,
                    toolbar_icon_px,
                    "Zoom In Preview",
                    move || false,
                    move || zoom_percent.update(|z| *z = (*z + 15).min(250)),
                ))
                .child(view().flex_1())
                // Pin Main File (tinymist.pinMain)
                .child(rail_icon_button_sized(
                    Icon::Pin,
                    toolbar_icon_px,
                    "Pin / Unpin Main Typst File (tinymist.pinMain)",
                    move || pinned_main.with(Option::is_some),
                    on_toggle_pin,
                ))
                // Command Autocomplete & Docs (Ctrl+Space)
                .child(rail_icon_button_sized(
                    Icon::Code,
                    toolbar_icon_px,
                    "Typst Autocomplete & Command Help (Ctrl+Space)",
                    move || false,
                    on_open_assist,
                ))
                // Format Document (typstyle via Tinymist LSP)
                .child(rail_icon_button_sized(
                    Icon::Wand,
                    toolbar_icon_px,
                    "Format Typst Document (typstyle)",
                    move || false,
                    on_format_doc,
                ))
                // Export PDF
                .child(rail_icon_button_sized(
                    Icon::Download,
                    toolbar_icon_px,
                    "Export Typst Document to PDF",
                    move || false,
                    on_export_pdf,
                ))
                // Force Refresh / Recompile
                .child(rail_icon_button_sized(
                    Icon::RefreshCw,
                    toolbar_icon_px,
                    "Recompile Typst Preview",
                    move || false,
                    on_recompile,
                )),
        )
        // Continuous Scrolling Output Document Viewport (supports Ctrl+Mouse Wheel zoom!)
        .child(
            scroll()
                .flex_1()
                .on_wheel(move |e: &WheelEvent| {
                    if e.modifiers.ctrl || e.modifiers.cmd {
                        let (_, dy) = e.delta.xy();
                        if dy < 0.0 {
                            zoom_percent.update(|z| *z = (*z + 15).min(250));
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
                        .p_4()
                        .gap_3()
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
                        // Continuous Scrolling Stack of Rendered Typst Pages
                        // Keyed strictly by `page_index` with reactive `image(move || ...)` so
                        // live edits update textures IN PLACE with zero flash & zero scroll reset!
                        // Diagnostic details stay in editor squiggles & Typst Studio -> Outline;
                        // toolchain paths stay in Settings & Typst Studio -> Export.
                        .child(when(
                            move || live_state.with(|s| !s.pages.is_empty()),
                            move || {
                                view()
                                    .flex_col()
                                    .items_center()
                                    .gap_4()
                                    .child(each(
                                        move || live_state.with(|s| s.pages.clone()),
                                        |p| p.page_index,
                                        move |page_sig, _idx| {
                                            view()
                                                .flex_col()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    view()
                                                        .p_1()
                                                        .rounded(px(6.0))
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
                                                        .child(
                                                            image(move || {
                                                                let p = page_sig.get();
                                                                if preview_dark.get()
                                                                    && !p.dark_data_uri.is_empty()
                                                                {
                                                                    p.dark_data_uri
                                                                } else {
                                                                    p.data_uri
                                                                }
                                                            })
                                                            .w(move || {
                                                                let base = if slide_mode.get() {
                                                                    540.0
                                                                } else {
                                                                    460.0
                                                                };
                                                                let scale =
                                                                    zoom_percent.get() as f32
                                                                        / 100.0;
                                                                px(base * scale)
                                                            })
                                                            .h(move || {
                                                                let p = page_sig.get();
                                                                let base = if slide_mode.get() {
                                                                    540.0
                                                                } else {
                                                                    460.0
                                                                };
                                                                let scale =
                                                                    zoom_percent.get() as f32
                                                                        / 100.0;
                                                                let w = base * scale;
                                                                let ratio = p.height_px as f32
                                                                    / p.width_px.max(1) as f32;
                                                                px(w * ratio)
                                                            })
                                                            .object_fit(ResizeMode::Contain),
                                                        ),
                                                )
                                                .child(
                                                    text(move || {
                                                        let num = page_sig.get().page_index + 1;
                                                        let total =
                                                            live_state.with(|s| s.pages.len());
                                                        let theme_tag = if preview_dark.get() {
                                                            " · Dark"
                                                        } else {
                                                            ""
                                                        };
                                                        format!("Page {num} / {total}{theme_tag}")
                                                    })
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                                )
                                        },
                                    ))
                            },
                        )),
                ),
        )
}
