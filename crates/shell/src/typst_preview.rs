//! Right-side continuous-scroll Typst Live Preview, Search, Pop-Out Window,
//! and Full-Screen Presentation + Speaker Mode console powered by:
//! - Persistent warm `typst watch` incremental rendering (high-DPI PNG / vector SVG with
//!   optional image-preserving Smart Dark Mode),
//! - Virtualized viewport windowing (only decodes visible pages ± 3 buffer pages, keeping RAM tiny
//!   and scrolling buttery smooth at 60+ fps even on 147+ page documents),
//! - Smooth 60/120 Hz fractional zoom via `SmoothZoomState`-compatible exponential easing +
//!   viewport-centered scroll anchoring,
//! - Smooth wheel glide (`scroll().smooth_wheel(true)`) + native 16px/96px scrollbars,
//! - In-preview full-text search across [`PageTextLayer`] runs with amber/orange match highlights,
//! - Visual SyncTeX jump-target cobalt highlight pulse (`PreviewJumpFlash`),
//! - Native preview text selection & copy (`PageTextLayer` drag selection + double-click word
//!   selection + translucent highlight rects + `Ctrl+C` clipboard copy),
//! - Exact bidirectional Tinymist SyncTeX (`click on preview → exact (line, col)` in editor &
//!   `editor cursor → smooth scroll preview`),
//! - Detached Pop-Out Preview window synced live to the same [`TypstLiveState`] & SyncTeX,
//! - Full-screen Slide Presentation overlay with freehand pen/highlighter ink drawing + detached
//!   dual-pane Speaker Console with live `MM:SS` elapsed timer and next-slide preview.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ecclesia_typst::{
    DetectedTool, InProcessCompileOutput, MAX_RENDER_PIXEL_PER_PT, PageTextLayer,
    PreviewBackgroundTheme, PreviewLinkHotspot, PreviewLinkTarget, RenderedPageBand,
    RenderedTypstPage, RgbaPageBuffer, SelectionHighlightRect, TypstPreviewResult,
    recolor_png_for_theme, recolor_rgba_for_theme, themed_rgba_content_hash,
};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, bar_tooltip, close_action_button, close_x_button,
    close_x_button_placed, compact_toolbar_icon_button, pill_badge, search_input, status_pill,
    top_tooltip,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_sized};
use nsh_base::{MarkdownOptions, button, input, text_view, theme};
use nsh_core::element::{AdaptiveColor, BorderCurve, ImageSrc, TouchClaim};
use nsh_core::geometry::{Percentage, deg, point};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::smooth_motion::{
    GPU_ZOOM_COMMIT_RATIO_HIGH, GPU_ZOOM_COMMIT_RATIO_LOW, GPU_ZOOM_SETTLE_DEBOUNCE_MS,
    gpu_zoom_spring, wheel_delta_to_zoom_notches,
};

/// Per-frame exponential ease factor for 60Hz smooth preview zoom (mirrors `smooth_motion`).
#[cfg(test)]
const PREVIEW_ZOOM_EASE_FACTOR: f32 = 0.28;

/// Snap threshold in percentage points for smooth preview zoom convergence.
const PREVIEW_ZOOM_SNAP_PCT: f32 = 0.25;

/// Self-contained preview zoom easing state aligned with `smooth_motion::SmoothZoomState`.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct PreviewZoomEasier {
    current_pct: f32,
    target_pct: f32,
    animating: bool,
}

#[cfg(test)]
impl PreviewZoomEasier {
    fn new(initial_pct: f32) -> Self {
        let clamped = if initial_pct.is_finite() {
            initial_pct.clamp(50.0, 300.0)
        } else {
            100.0
        };
        Self {
            current_pct: clamped,
            target_pct: clamped,
            animating: false,
        }
    }

    fn set_target(&mut self, target_pct: f32) {
        if !target_pct.is_finite() {
            return;
        }
        self.target_pct = target_pct.clamp(50.0, 300.0);
        self.animating = (self.target_pct - self.current_pct).abs() >= PREVIEW_ZOOM_SNAP_PCT;
        if !self.animating {
            self.current_pct = self.target_pct;
        }
    }

    fn step_frame_dt(&mut self, dt_factor: f32) -> (bool, f32) {
        if !self.animating {
            return (false, self.current_pct);
        }
        let diff = self.target_pct - self.current_pct;
        if diff.abs() < PREVIEW_ZOOM_SNAP_PCT {
            self.current_pct = self.target_pct;
            self.animating = false;
            return (true, self.current_pct);
        }
        let dt = if dt_factor.is_finite() && dt_factor > 0.0 {
            dt_factor.clamp(0.05, 4.0)
        } else {
            1.0
        };
        let ease = 1.0 - (1.0 - PREVIEW_ZOOM_EASE_FACTOR).powf(dt);
        let next = (self.current_pct + diff * ease).clamp(50.0, 300.0);
        if (self.target_pct - next).abs() < PREVIEW_ZOOM_SNAP_PCT {
            self.current_pct = self.target_pct;
            self.animating = false;
        } else {
            self.current_pct = next;
        }
        (true, self.current_pct)
    }
}

/// Preserves the reading center point across a zoom transition (`old_scale -> new_scale`).
fn anchor_preview_scroll_y(
    old_scroll_y: f32,
    old_scale: f32,
    new_scale: f32,
    viewport_h: f32,
) -> f32 {
    let safe_scroll = if old_scroll_y.is_finite() {
        old_scroll_y.max(0.0)
    } else {
        0.0
    };
    if !old_scale.is_finite() || !new_scale.is_finite() || old_scale <= 0.0 || new_scale <= 0.0 {
        return safe_scroll;
    }
    let half_view = if viewport_h.is_finite() {
        viewport_h.max(0.0) * 0.5
    } else {
        0.0
    };
    ((safe_scroll + half_view) * (new_scale / old_scale) - half_view).max(0.0)
}

/// Compact inter-page vertical gap in logical points (reduced by >80% from the previous ~48px gap).
pub const PREVIEW_PAGE_GAP_PX: f32 = 6.0;

/// Compact outer vertical padding around the page stack in logical points.
pub const PREVIEW_OUTER_PAD_PX: f32 = 6.0;

/// Horizontal padding + scrollbar clearance reserved when computing Fit-Width and Fit-Page zoom.
const PREVIEW_FIT_H_MARGIN_PX: f32 = 36.0;

/// Extra vertical breathing room reserved when computing Fit-Page zoom.
const PREVIEW_FIT_V_MARGIN_PX: f32 = 16.0;

/// Extra buffer pages kept mounted above and below the visible viewport window at normal zoom.
/// At high zoom (`page_h >= 0.65 * viewport_h`), adaptive overscan tightens to `1` page to keep
/// preview memory and GPU texture pressure minimal.
const VIRTUAL_OVERSCAN_PAGES: usize = 2;

/// Rasterization scale threshold (`px/pt`) above which Ecclesia renders a compact full-page base
/// (`PREVIEW_HIGH_ZOOM_BASE_SCALE`) underneath plus an exact-1:1 physical-pixel viewport band
/// (`RenderedPageBand`, up to `6.0 px/pt` = `432 PPI`) covering ONLY the visible slice of the page.
/// This delivers native-PDF sharpness at `200%–300%` HiDPI zoom while cutting RAM & CPU by 70–85%.
pub const PREVIEW_BAND_THRESHOLD_SCALE: f32 = 2.25;

/// Lightweight full-page base rasterization scale (`108 PPI = 1.50 px/pt`, ~`4.5 MiB`) kept beneath
/// high-zoom viewport bands so rapid scrolling and smooth zooming never flash blank.
pub const PREVIEW_HIGH_ZOOM_BASE_SCALE: f32 = 1.50;

/// Vertical overscan cushion (in logical DIPs above and below the visible viewport) included in
/// each crisp HiDPI viewport band so micro-scrolls stay native-PDF sharp without re-rendering.
const PREVIEW_BAND_OVERSCAN_DIP: f32 = 180.0;

/// Coalesced background rasterization request covering visible base pages and (at high zoom /
/// HiDPI) exact 1:1 physical-pixel viewport bands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PreviewRasterRequest {
    /// Inclusive first visible page index.
    pub lo: usize,
    /// Inclusive last visible page index.
    pub hi: usize,
    /// Compact full-page base scale (equals `exact_scale` at normal zoom, capped to
    /// [`PREVIEW_HIGH_ZOOM_BASE_SCALE`] at high HiDPI zoom where `bands` supply 1:1 crispness).
    pub base_scale: f32,
    /// Exact 1:1 physical-pixel scale (`1.0..=6.0 px/pt`, up to `432 PPI`).
    pub exact_scale: f32,
    /// Visible page vertical slices `(page_index, y0_pt, y1_pt)` requiring crisp 1:1 HiDPI band
    /// overlays when `exact_scale > PREVIEW_BAND_THRESHOLD_SCALE`.
    pub bands: Vec<(usize, f32, f32)>,
}

/// Maximum rendered freehand ink dots kept per slide to guarantee silky 60fps painting.
const MAX_PRESENTATION_INK_DOTS: usize = 1200;

/// Split-pane layout mode for the Typst editor and live preview pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewLayoutSplit {
    /// Side-by-side source editor and live Typst preview (default).
    #[default]
    Split,
    /// Full-width Typst source editor (preview pane hidden).
    EditorOnly,
    /// Full-width Typst live preview (source editor hidden).
    PreviewOnly,
}

impl PreviewLayoutSplit {
    /// Cycles to the next layout mode (`Split -> PreviewOnly -> EditorOnly -> Split`).
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Split => Self::PreviewOnly,
            Self::PreviewOnly => Self::EditorOnly,
            Self::EditorOnly => Self::Split,
        }
    }

    /// Compact human-readable label suitable for toolbar and status bar pills.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Split => "Split",
            Self::EditorOnly => "Editor",
            Self::PreviewOnly => "Preview",
        }
    }
}

/// Visual SyncTeX jump-target highlight pulse rendered as a glowing cobalt translucent band
/// across the jumped `(page_index, y_pt)` location on a preview page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewJumpFlash {
    /// Zero-based preview page index receiving the SyncTeX jump.
    pub page_index: usize,
    /// Target vertical position in top-left Typst points (`pt`).
    pub y_pt: f32,
    /// Monotonic sequence number so repeated jumps to the same line re-trigger the pulse.
    pub seq: u64,
}

/// Reactive state for in-preview full-text search across extracted [`PageTextLayer`] runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewSearchState {
    /// Whether the inline preview search bar is currently visible.
    pub open: bool,
    /// Current search query entered by the user.
    pub query: String,
    /// All matching bounding rectangles across every page in document reading order.
    pub matches: Vec<SelectionHighlightRect>,
    /// Zero-based index of the currently focused match inside `matches`.
    pub active_idx: usize,
}

impl PreviewSearchState {
    /// Updates the query, recomputes all matches against `layers`, and resets `active_idx` to `0`.
    pub fn set_query(&mut self, query: String, layers: &[PageTextLayer]) {
        self.query = query;
        self.matches = search_preview_text_layers(layers, &self.query);
        self.active_idx = 0;
    }

    /// Recomputes `matches` against updated `layers` while clamping `active_idx` into range.
    pub fn refresh_matches(&mut self, layers: &[PageTextLayer]) {
        self.matches = search_preview_text_layers(layers, &self.query);
        if self.matches.is_empty() || self.active_idx >= self.matches.len() {
            self.active_idx = 0;
        }
    }

    /// Returns the currently focused match rectangle, if any.
    #[must_use]
    pub fn active_match(&self) -> Option<SelectionHighlightRect> {
        self.matches.get(self.active_idx).copied()
    }

    /// Advances to the next match (wrapping around to `0`) and returns it.
    pub fn next_match(&mut self) -> Option<SelectionHighlightRect> {
        if self.matches.is_empty() {
            self.active_idx = 0;
            return None;
        }
        self.active_idx = (self.active_idx + 1) % self.matches.len();
        self.matches.get(self.active_idx).copied()
    }

    /// Moves to the previous match (wrapping around to the end) and returns it.
    pub fn prev_match(&mut self) -> Option<SelectionHighlightRect> {
        if self.matches.is_empty() {
            self.active_idx = 0;
            return None;
        }
        self.active_idx = self
            .active_idx
            .checked_sub(1)
            .unwrap_or(self.matches.len() - 1);
        self.matches.get(self.active_idx).copied()
    }

    /// Formats a compact match counter label such as `"3 / 14"` or `"0 / 0"`.
    #[must_use]
    pub fn match_counter_label(&self) -> String {
        if self.matches.is_empty() {
            "0 / 0".to_owned()
        } else {
            format!("{} / {}", self.active_idx + 1, self.matches.len())
        }
    }
}

/// Reactive state for full-screen slide presentation mode, detached speaker console, and live
/// freehand highlighter/pen drawing in normalized `0.0..=1.0` slide coordinates.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PresentationState {
    /// Whether the full-screen presentation stage overlay is currently open.
    pub open: bool,
    /// Whether the detached Speaker Console window is currently open.
    pub speaker_open: bool,
    /// Zero-based index of the active slide.
    pub current_slide: usize,
    /// Unix timestamp (seconds) when the presentation timer started or was last reset.
    pub started_unix_s: u64,
    /// Completed freehand ink strokes as sequences of normalized `(x, y)` coordinates in `0.0..=1.0`.
    pub strokes: Vec<Vec<(f32, f32)>>,
    /// In-progress freehand ink stroke currently being drawn on the active slide.
    pub active_stroke: Vec<(f32, f32)>,
}

impl PresentationState {
    /// Starts presentation mode at `slide_index` (clamped to `page_count`), resetting the timer.
    pub fn start(&mut self, slide_index: usize, page_count: usize) {
        self.open = true;
        self.current_slide = if page_count == 0 {
            0
        } else {
            slide_index.min(page_count - 1)
        };
        self.started_unix_s = current_unix_secs();
        self.strokes.clear();
        self.active_stroke.clear();
    }

    /// Exits presentation mode and closes any associated speaker state.
    pub fn stop(&mut self) {
        self.open = false;
        self.speaker_open = false;
        self.active_stroke.clear();
    }

    /// Jumps to `slide_index` (clamped to `page_count`) and clears per-slide ink annotations.
    pub fn go_to_slide(&mut self, slide_index: usize, page_count: usize) {
        if page_count == 0 {
            self.current_slide = 0;
            return;
        }
        let target = slide_index.min(page_count - 1);
        if target != self.current_slide {
            self.current_slide = target;
            self.clear_ink();
        }
    }

    /// Advances to the next slide if not already on the final slide.
    pub fn next_slide(&mut self, page_count: usize) {
        if page_count > 0 && self.current_slide + 1 < page_count {
            self.current_slide += 1;
            self.clear_ink();
        }
    }

    /// Moves back to the previous slide if not already on slide `0`.
    pub fn prev_slide(&mut self) {
        if self.current_slide > 0 {
            self.current_slide -= 1;
            self.clear_ink();
        }
    }

    /// Clears all completed and active freehand ink strokes on the current slide.
    pub fn clear_ink(&mut self) {
        self.strokes.clear();
        self.active_stroke.clear();
    }

    /// Resets the elapsed presentation timer to `00:00` starting now.
    pub fn reset_timer(&mut self) {
        self.started_unix_s = current_unix_secs();
    }

    /// Formats the elapsed duration between `started_unix_s` and `now_unix_s` as `MM:SS`.
    #[must_use]
    pub fn elapsed_mm_ss(&self, now_unix_s: u64) -> String {
        let elapsed = if self.started_unix_s == 0 {
            0
        } else {
            now_unix_s.saturating_sub(self.started_unix_s)
        };
        let mins = elapsed / 60;
        let secs = elapsed % 60;
        format!("{mins:02}:{secs:02}")
    }
}

/// Returns the current wall-clock Unix timestamp in whole seconds.
#[must_use]
pub fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Reactive live state of the right-side Typst preview compiler, Tinymist LSP, and text layer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TypstLiveState {
    /// Whether an initial or manual compilation is currently in flight.
    pub compiling: bool,
    /// Whether the persistent warm `typst watch` engine is actively running.
    pub watch_active: bool,
    /// Whether the zero-subprocess in-process Typst 0.15.1 engine is driving this preview.
    pub in_process_active: bool,
    /// Detected system or user-configured `typst` binary.
    pub detected_typst: Option<DetectedTool>,
    /// Detected system or user-configured `tinymist` binary.
    pub detected_tinymist: Option<DetectedTool>,
    /// Live PID of the background `tinymist lsp` process when running.
    pub tinymist_pid: Option<u32>,
    /// Rendered vector SVG / PNG page descriptors from the latest compile.
    pub pages: Vec<RenderedTypstPage>,
    /// Clickable internal (`#link(<label>)`, TOC) and external URL link hotspots extracted
    /// directly from compiled Typst layout frames.
    pub links: Vec<PreviewLinkHotspot>,
    /// Extracted per-page selectable text layers for drag-select, search & copy.
    pub text_layers: Vec<PageTextLayer>,
    /// Whether the preview pane is displaying Typst's live HTML export preview (`HtmlDocument`).
    pub html_preview_mode: bool,
    /// Pretty-formatted raw HTML5 emitted by in-process `typst_html::html`.
    pub html_source: String,
    /// Structured Markdown projection of the live `HtmlDocument` rendered by NSH `TextView`.
    pub html_preview_markdown: String,
    /// Toggle inside HTML Preview Mode to inspect raw HTML5 source instead of rendered preview.
    pub html_show_raw_source: bool,
    /// Compiler wall time in milliseconds of the last run.
    pub compile_time_ms: u64,
    /// Compiler error or diagnostic summary if the last compile failed.
    pub error_text: Option<String>,
    /// Human-readable diagnostic lines parsed from Typst stderr / Tinymist LSP.
    pub diagnostic_lines: Vec<String>,
}

impl TypstLiveState {
    /// Applies a finished [`InProcessCompileOutput`] (zero subprocesses) into this reactive state
    /// without discarding last-known-good pages on transient mid-typing syntax errors.
    pub fn apply_in_process_result(&mut self, res: InProcessCompileOutput) {
        self.compiling = false;
        self.in_process_active = true;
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
        if res.succeeded {
            self.pages = res.pages;
            self.links = res.links;
            self.text_layers = res.text_layers;
            self.error_text = None;
        } else {
            let summary = self.diagnostic_lines.join("\n");
            self.error_text = if summary.is_empty() {
                Some("Typst compilation error".to_owned())
            } else {
                Some(summary)
            };
        }
    }

    /// Finds the first clickable [`PreviewLinkHotspot`] containing `(x_pt, y_pt)` on `page_index`.
    #[must_use]
    pub fn find_link_at(
        &self,
        page_index: usize,
        x_pt: f32,
        y_pt: f32,
    ) -> Option<PreviewLinkHotspot> {
        const HIT_PAD_PT: f32 = 2.0;
        self.links
            .iter()
            .find(|link| {
                link.page_index == page_index
                    && x_pt >= link.x_pt - HIT_PAD_PT
                    && x_pt <= link.x_pt + link.w_pt + HIT_PAD_PT
                    && y_pt >= link.y_pt - HIT_PAD_PT
                    && y_pt <= link.y_pt + link.h_pt + HIT_PAD_PT
            })
            .cloned()
    }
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

/// Performs a case-insensitive substring search across every [`PageTextLayer`] run, returning
/// exact per-occurrence [`SelectionHighlightRect`]s in document reading order.
///
/// Handles arbitrary Unicode case folding safely without panicking on multi-byte boundaries or
/// character-count changes during lowercasing.
#[must_use]
pub fn search_preview_text_layers(
    layers: &[PageTextLayer],
    query: &str,
) -> Vec<SelectionHighlightRect> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = query.to_lowercase().chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }

    let mut hits = Vec::new();
    for layer in layers {
        for run in &layer.runs {
            if run.text.is_empty() || run.width_pt <= 0.0 {
                continue;
            }
            let orig_char_count = run.text.chars().count();
            if orig_char_count == 0 {
                continue;
            }
            // Build parallel lowered char buffer and original char-index map so Unicode case
            // expansions (e.g. `İ` -> `i\u{307}`) still map cleanly back to run geometry.
            let mut lowered: Vec<char> = Vec::with_capacity(orig_char_count);
            let mut orig_map: Vec<usize> = Vec::with_capacity(orig_char_count);
            for (orig_idx, ch) in run.text.chars().enumerate() {
                for lc in ch.to_lowercase() {
                    lowered.push(lc);
                    orig_map.push(orig_idx);
                }
            }
            if lowered.len() < needle.len() {
                continue;
            }

            let total_chars = orig_char_count as f32;
            let mut pos = 0usize;
            while pos + needle.len() <= lowered.len() {
                if lowered[pos..pos + needle.len()] == needle[..] {
                    let start_c = orig_map[pos];
                    let end_c = orig_map[pos + needle.len() - 1];
                    let x0 = run.x_pt + (start_c as f32 / total_chars) * run.width_pt;
                    let x1 = run.x_pt + ((end_c + 1) as f32 / total_chars) * run.width_pt;
                    hits.push(SelectionHighlightRect {
                        page_index: layer.page_index,
                        x_pt: x0,
                        y_pt: run.y_pt,
                        width_pt: (x1 - x0).max(4.0),
                        height_pt: run.height_pt.max(6.0),
                    });
                    pos += needle.len();
                } else {
                    pos += 1;
                }
            }
        }
    }
    hits
}

/// Computes the rendered display width & height (in logical points) of `page` at integer
/// `zoom_percent` (`50..=300`).
#[must_use]
pub fn page_display_size(
    page: &RenderedTypstPage,
    zoom_percent: u32,
    slide_mode: bool,
) -> (f32, f32) {
    page_display_size_f32(page, zoom_percent as f32, slide_mode)
}

/// Effective physical device pixels per logical DIP in the preview viewport across all platforms.
///
/// On Windows, `nsh-platform-windows` already folds the live overall UI scale into `pixel_ratio()`.
/// On macOS and Linux, the root shell applies overall UI scale via GPU transform, so we multiply
/// `pixel_ratio()` by `ui_scale::ui_zoom_scale()`.
#[must_use]
pub fn effective_preview_dpr() -> f32 {
    let raw = nsh_core::prelude::pixel_ratio();
    let safe_dpr = if raw.is_finite() && raw > 0.25 {
        raw
    } else {
        1.0
    };
    #[cfg(windows)]
    let total = safe_dpr;
    #[cfg(not(windows))]
    let total = safe_dpr * ecclesia_ui::ui_scale::ui_zoom_scale();
    total.clamp(0.5, 4.0)
}

/// Snaps a logical DIP coordinate/dimension to the nearest whole physical pixel boundary at `dpr`
/// so 1:1 rasterized page bitmaps never suffer sub-pixel horizontal or vertical smear.
#[must_use]
pub fn snap_to_physical_px(dip: f32, dpr: f32) -> f32 {
    if !dip.is_finite() {
        return 0.0;
    }
    let safe_dpr = if dpr.is_finite() && dpr > 0.25 {
        dpr.clamp(0.5, 4.0)
    } else {
        1.0
    };
    (dip * safe_dpr).round() / safe_dpr
}

/// Computes the exact 1:1 physical `pixel_per_pt` so a Typst page of width `page_width_pt`
/// displayed at `zoom_pct` (`50.0..=300.0`) on a display with effective pixel ratio `dpr` maps
/// 1 rasterized Typst pixel to 1 physical monitor pixel (up to `6.0 px/pt` = `432 PPI`).
#[must_use]
pub fn exact_preview_pixel_per_pt(
    zoom_pct: f32,
    page_width_pt: f32,
    slide_mode: bool,
    effective_dpr: f32,
) -> f32 {
    let base = if slide_mode { 540.0 } else { 460.0 };
    let safe_zoom = if zoom_pct.is_finite() {
        zoom_pct.clamp(50.0, 300.0)
    } else {
        100.0
    };
    let safe_w_pt = if page_width_pt.is_finite() && page_width_pt > 1.0 {
        page_width_pt
    } else {
        595.28
    };
    let safe_dpr = if effective_dpr.is_finite() && effective_dpr > 0.25 {
        effective_dpr.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let display_w_dip = base * (safe_zoom / 100.0);
    let phys_w_px = (display_w_dip * safe_dpr).round().max(1.0);
    (phys_w_px / safe_w_pt).clamp(1.0, MAX_RENDER_PIXEL_PER_PT)
}

/// Chooses the compact full-page base scale for a requested 1:1 `exact_scale`.
///
/// Below [`PREVIEW_BAND_THRESHOLD_SCALE`], the full page itself is rasterized at `exact_scale`.
/// Above it (`200%–300%` HiDPI zoom), the full page stays lightweight (`1.50 px/pt`, ~`4.5 MiB`)
/// while [`RenderedPageBand`] renders ONLY the visible viewport slice at `exact_scale`.
#[must_use]
pub fn preview_base_scale_for(exact_scale: f32) -> f32 {
    let safe = if exact_scale.is_finite() {
        exact_scale.clamp(1.0, MAX_RENDER_PIXEL_PER_PT)
    } else {
        PREVIEW_HIGH_ZOOM_BASE_SCALE
    };
    if safe > PREVIEW_BAND_THRESHOLD_SCALE {
        PREVIEW_HIGH_ZOOM_BASE_SCALE
    } else {
        safe
    }
}

/// Computes the optimal rasterization `pixel_per_pt` for an A4 page displayed at `zoom_pct`
/// (`50.0..=300.0`) at the live display pixel ratio (`effective_preview_dpr()`).
#[must_use]
pub fn target_preview_pixel_per_pt(zoom_pct: f32) -> f32 {
    exact_preview_pixel_per_pt(zoom_pct, 595.28, false, effective_preview_dpr())
}

/// Computes the rendered display width & height (in logical points) of `page` at a continuous
/// fractional `zoom_pct` (`50.0..=300.0`), powering silky 60/120 Hz smooth zoom transitions.
#[must_use]
pub fn page_display_size_f32(
    page: &RenderedTypstPage,
    zoom_pct: f32,
    slide_mode: bool,
) -> (f32, f32) {
    let base = if slide_mode { 540.0 } else { 460.0 };
    let safe_zoom = if zoom_pct.is_finite() {
        zoom_pct.clamp(50.0, 300.0)
    } else {
        100.0
    };
    let scale = safe_zoom / 100.0;
    let w = base * scale;
    let ratio = page.height_pt() / page.width_pt().max(1.0);
    (w, (w * ratio).max(40.0))
}

/// Physical-pixel-snapped version of [`page_display_size_f32`] guaranteeing whole physical pixel
/// dimensions on 100%/125%/150%/200% displays with zero sub-pixel resampling blur.
#[must_use]
pub fn page_display_size_snapped(
    page: &RenderedTypstPage,
    zoom_pct: f32,
    slide_mode: bool,
    dpr: f32,
) -> (f32, f32) {
    let (raw_w, _) = page_display_size_f32(page, zoom_pct, slide_mode);
    let ratio = page.height_pt() / page.width_pt().max(1.0);
    let w = snap_to_physical_px(raw_w, dpr).max(40.0);
    let h = snap_to_physical_px(w * ratio, dpr).max(40.0);
    (w, h)
}

/// Computes the exact Typst-point vertical slices `(page_index, y0_pt, y1_pt)` of pages currently
/// visible inside `[scroll_y .. scroll_y + viewport_h]` (padded by [`PREVIEW_BAND_OVERSCAN_DIP`]
/// above and below) for low-memory exact-1:1 HiDPI band rasterization.
#[must_use]
pub fn visible_page_bands_pt(
    pages: &[RenderedTypstPage],
    scroll_y: f32,
    viewport_h: f32,
    zoom_pct: f32,
    slide_mode: bool,
) -> Vec<(usize, f32, f32)> {
    if pages.is_empty() {
        return Vec::new();
    }
    let view_top = (scroll_y.max(0.0) - PREVIEW_BAND_OVERSCAN_DIP).max(0.0);
    let view_bot = scroll_y.max(0.0) + viewport_h.max(400.0) + PREVIEW_BAND_OVERSCAN_DIP;
    let mut y = PREVIEW_OUTER_PAD_PX;
    let mut bands = Vec::new();

    for (idx, p) in pages.iter().enumerate() {
        let (_, h_dip) = page_display_size_f32(p, zoom_pct, slide_mode);
        let page_top = y;
        let page_bot = y + h_dip;
        if page_bot >= view_top && page_top <= view_bot {
            let vis_top = view_top.max(page_top) - page_top;
            let vis_bot = view_bot.min(page_bot) - page_top;
            let h_pt = p.height_pt().max(1.0);
            let y0_pt = ((vis_top / h_dip.max(1.0)) * h_pt).clamp(0.0, h_pt);
            let y1_pt = ((vis_bot / h_dip.max(1.0)) * h_pt).clamp(y0_pt, h_pt);
            if y1_pt - y0_pt >= 1.0 {
                bands.push((idx, y0_pt, y1_pt));
            }
        }
        y = page_bot + PREVIEW_PAGE_GAP_PX;
        if page_top > view_bot {
            break;
        }
    }
    bands
}

/// Computes the continuous zoom percentage (`50.0..=300.0`) that fits `page` cleanly across
/// `viewport_w` (accounting for preview padding and scrollbar clearance).
#[must_use]
pub fn compute_fit_width_zoom(page: &RenderedTypstPage, viewport_w: f32, slide_mode: bool) -> f32 {
    let _ = page;
    compute_fit_width_zoom_for_viewport(viewport_w, slide_mode)
}

#[must_use]
fn compute_fit_width_zoom_for_viewport(viewport_w: f32, slide_mode: bool) -> f32 {
    if !viewport_w.is_finite() || viewport_w <= 0.0 {
        return 100.0;
    }
    let base = if slide_mode { 540.0 } else { 460.0 };
    let avail_w = (viewport_w - PREVIEW_FIT_H_MARGIN_PX).max(120.0);
    ((avail_w / base) * 100.0).clamp(50.0, 300.0)
}

/// Computes the continuous zoom percentage (`50.0..=300.0`) that fits the entire `page` inside
/// `(viewport_w, viewport_h)` with neither horizontal nor vertical clipping.
#[must_use]
pub fn compute_fit_page_zoom(
    page: &RenderedTypstPage,
    viewport_w: f32,
    viewport_h: f32,
    slide_mode: bool,
) -> f32 {
    if !viewport_w.is_finite() || !viewport_h.is_finite() || viewport_w <= 0.0 || viewport_h <= 0.0
    {
        return 100.0;
    }
    let base = if slide_mode { 540.0 } else { 460.0 };
    let avail_w = (viewport_w - PREVIEW_FIT_H_MARGIN_PX).max(120.0);
    let avail_h = (viewport_h - 2.0 * PREVIEW_OUTER_PAD_PX - PREVIEW_FIT_V_MARGIN_PX).max(120.0);
    let ratio = page.height_pt() / page.width_pt().max(1.0);
    let zoom_w = (avail_w / base) * 100.0;
    let zoom_h = (avail_h / (base * ratio).max(1.0)) * 100.0;
    zoom_w.min(zoom_h).clamp(50.0, 300.0)
}

/// Computes the aspect-fitted `(width_px, height_px)` of `page` centered inside a presentation
/// or speaker stage of size `(stage_w, stage_h)` with `pad_px` margin around each edge.
#[must_use]
pub fn fit_slide_in_stage(
    page: &RenderedTypstPage,
    stage_w: f32,
    stage_h: f32,
    pad_px: f32,
) -> (f32, f32) {
    let sw = if stage_w.is_finite() { stage_w } else { 960.0 };
    let sh = if stage_h.is_finite() { stage_h } else { 600.0 };
    let pad = if pad_px.is_finite() {
        pad_px.max(0.0)
    } else {
        0.0
    };
    let avail_w = (sw - pad * 2.0).max(160.0);
    let avail_h = (sh - pad * 2.0).max(120.0);
    let aspect = (page.width_pt().max(1.0) / page.height_pt().max(1.0)).clamp(0.2, 5.0);
    let mut w = avail_w;
    let mut h = w / aspect;
    if h > avail_h {
        h = avail_h;
        w = h * aspect;
    }
    (w.max(80.0), h.max(60.0))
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
    compute_page_scroll_y_f32(pages, target_page, y_pt, zoom_percent as f32, slide_mode)
}

/// Fractional-zoom version of [`compute_page_scroll_y`] matching [`page_display_size_f32`].
#[must_use]
pub fn compute_page_scroll_y_f32(
    pages: &[RenderedTypstPage],
    target_page: usize,
    y_pt: f32,
    zoom_pct: f32,
    slide_mode: bool,
) -> f32 {
    let mut y = PREVIEW_OUTER_PAD_PX;
    for (idx, p) in pages.iter().enumerate() {
        let (_, h) = page_display_size_f32(p, zoom_pct, slide_mode);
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
    visible_page_window_f32(pages, scroll_y, viewport_h, zoom_percent as f32, slide_mode)
}

/// Fractional-zoom version of [`visible_page_window`] matching [`page_display_size_f32`].
#[must_use]
pub fn visible_page_window_f32(
    pages: &[RenderedTypstPage],
    scroll_y: f32,
    viewport_h: f32,
    zoom_pct: f32,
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
    let mut first_page_h: f32 = 0.0;

    for (idx, p) in pages.iter().enumerate() {
        let (_, h) = page_display_size_f32(p, zoom_pct, slide_mode);
        let page_top = y;
        let page_bot = y + h;
        if page_bot >= view_top && page_top <= view_bot {
            if first.is_none() {
                first = Some(idx);
                first_page_h = h;
            }
            last = idx;
        }
        y = page_bot + PREVIEW_PAGE_GAP_PX;
    }

    // Adaptive overscan: at high zoom (where one page fills most or all of the viewport), keep
    // only ±1 neighbor page mounted instead of ±2..3, cutting peak RAM & GPU texture uploads by
    // 50–70% while keeping continuous scrolling instant.
    let overscan = if first_page_h >= viewport_h.max(400.0) * 0.65 {
        1
    } else {
        VIRTUAL_OVERSCAN_PAGES
    };
    let lo = first.unwrap_or(0).saturating_sub(overscan);
    let hi = (last + overscan).min(pages.len() - 1);
    (lo, hi)
}

/// Returns the 0-based page index currently centered near the upper third of the viewport.
#[must_use]
pub fn current_page_at_scroll_y(
    pages: &[RenderedTypstPage],
    scroll_y: f32,
    viewport_h: f32,
    zoom_pct: f32,
    slide_mode: bool,
) -> usize {
    if pages.is_empty() {
        return 0;
    }
    let anchor_y = scroll_y.max(0.0) + viewport_h.max(200.0) * 0.30;
    let mut y = PREVIEW_OUTER_PAD_PX;
    for (idx, p) in pages.iter().enumerate() {
        let (_, h) = page_display_size_f32(p, zoom_pct, slide_mode);
        let page_bot = y + h;
        if anchor_y <= page_bot + PREVIEW_PAGE_GAP_PX * 0.5 {
            return idx;
        }
        y = page_bot + PREVIEW_PAGE_GAP_PX;
    }
    pages.len() - 1
}

/// Flattens completed and active normalized ink strokes into an interpolated list of `(key, nx, ny)`
/// dots capped at [`MAX_PRESENTATION_INK_DOTS`] for lightweight 60fps rendering.
#[must_use]
fn flatten_ink_points(
    strokes: &[Vec<(f32, f32)>],
    active: &[(f32, f32)],
) -> Vec<(usize, f32, f32)> {
    let mut out = Vec::new();
    let mut append_stroke = |pts: &[(f32, f32)]| {
        if pts.is_empty() || out.len() >= MAX_PRESENTATION_INK_DOTS {
            return;
        }
        let mut prev = pts[0];
        out.push((out.len(), prev.0.clamp(0.0, 1.0), prev.1.clamp(0.0, 1.0)));
        for &(nx, ny) in &pts[1..] {
            if out.len() >= MAX_PRESENTATION_INK_DOTS {
                break;
            }
            let cx = nx.clamp(0.0, 1.0);
            let cy = ny.clamp(0.0, 1.0);
            let dx = cx - prev.0;
            let dy = cy - prev.1;
            let dist = (dx * dx + dy * dy).sqrt();
            // Fill gaps on fast mouse strokes so highlighter lines stay visually continuous.
            let steps = ((dist / 0.008).ceil() as usize).clamp(1, 16);
            for step in 1..=steps {
                if out.len() >= MAX_PRESENTATION_INK_DOTS {
                    break;
                }
                let t = step as f32 / steps as f32;
                out.push((out.len(), prev.0 + dx * t, prev.1 + dy * t));
            }
            prev = (cx, cy);
        }
    };

    for stroke in strokes {
        append_stroke(stroke);
    }
    append_stroke(active);
    out
}

/// Per-viewport `O(1)` cache mapping `page_index -> (content_hash, ImageSrc)` so unchanged
/// in-memory RGBA pages hand NSH the exact same `ImageSrc` (`nsh-rgba://...` key) and hit NSH's
/// Direct2D GPU bitmap cache with zero texture re-upload, while edited or scrolled-off pages drop
/// their previous lease so NSH `v0.9.0` `#4152` immediately evicts stale GPU bitmaps.
#[derive(Clone, Default)]
struct RgbaImageSrcCache(Rc<RefCell<HashMap<usize, (u128, ImageSrc)>>>);

impl RgbaImageSrcCache {
    fn get_or_insert(&self, page_index: usize, buf: &RgbaPageBuffer) -> ImageSrc {
        let mut map = self.0.borrow_mut();
        if let Some((cached_hash, cached_src)) = map.get(&page_index)
            && *cached_hash == buf.content_hash
        {
            return cached_src.clone();
        }
        let src = ImageSrc::rgba(buf.width, buf.height, Arc::clone(&buf.pixels));
        map.insert(page_index, (buf.content_hash, src.clone()));
        src
    }

    fn retain_visible(&self, lo: usize, hi: usize) {
        self.0.borrow_mut().retain(|&idx, _| idx >= lo && idx <= hi);
    }
}

/// Fast non-decoding check for whether `page` needs NSH's CSS dark-mode inversion filter.
fn page_needs_css_dark_invert(
    page: &RenderedTypstPage,
    dark_mode: bool,
    preserve_images_in_dark: bool,
) -> bool {
    themed_page_needs_css_dark_invert(
        page,
        if dark_mode {
            PreviewBackgroundTheme::Dark
        } else {
            PreviewBackgroundTheme::Original
        },
        dark_mode,
        preserve_images_in_dark,
    )
}

fn preserved_dark_sidecar_path(png_path: &Path) -> PathBuf {
    let stem = png_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("page");
    png_path.with_file_name(format!("{stem}.dark-preserve.png"))
}

fn rgb_to_hsla([r, g, b]: [u8; 3]) -> Hsla {
    let hex = format!("#{r:02x}{g:02x}{b:02x}");
    Hsla::parse_hex(&hex).unwrap_or_else(|_| hsla(0.0, 0.0, 0.5, 1.0))
}

fn themed_png_sidecar_path(
    png_path: &Path,
    bg_theme: PreviewBackgroundTheme,
    preserve_images: bool,
) -> PathBuf {
    let stem = png_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("page");
    let tag = if preserve_images { "keep" } else { "all" };
    png_path.with_file_name(format!("{stem}.bg-{}-{tag}.png", bg_theme.id()))
}

/// Pre-builds themed in-memory RGBA buffers (base pages AND any crisp HiDPI viewport bands) on a
/// background worker thread before publishing compiled pages to the UI thread.
pub(crate) fn prebuild_themed_pages(
    pages: &mut [RenderedTypstPage],
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
    preserve_images: bool,
) {
    let eff = effective_preview_theme(bg_theme, dark_mode);
    if eff == PreviewBackgroundTheme::Original {
        for page in pages {
            page.themed_rgba_buffer = None;
            if let Some(band) = page.crisp_band.as_mut() {
                band.themed_rgba_buffer = None;
            }
        }
        return;
    }
    for page in pages {
        if let Some(base) = page.rgba_buffer.as_ref() {
            let expected_hash = themed_rgba_content_hash(base.content_hash, eff, preserve_images);
            let already_ready = page
                .themed_rgba_buffer
                .as_ref()
                .is_some_and(|(t, keep, b)| {
                    *t == eff && *keep == preserve_images && b.content_hash == expected_hash
                });
            if !already_ready {
                let recolored = recolor_rgba_for_theme(&base.pixels, eff, preserve_images);
                if let Some(buf) =
                    RgbaPageBuffer::new(base.width, base.height, expected_hash, recolored)
                {
                    page.set_themed_rgba(eff, preserve_images, buf);
                }
            }
        } else if page.is_file_png()
            && let Some(path) = page.svg_path.as_deref()
        {
            let _ = ensure_themed_png(path, eff, preserve_images);
        }
        if let Some(band) = page.crisp_band.as_mut() {
            prebuild_themed_band(band, bg_theme, dark_mode, preserve_images);
        }
    }
}

/// Pre-builds a themed straight-RGBA8 pixel buffer on a single [`RenderedPageBand`] off the UI
/// thread so reading themes (Dark, Sepia, Charcoal, Espresso, OLED, High Contrast) apply crisply
/// to high-zoom viewport bands too.
pub(crate) fn prebuild_themed_band(
    band: &mut RenderedPageBand,
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
    preserve_images: bool,
) {
    let eff = effective_preview_theme(bg_theme, dark_mode);
    if eff == PreviewBackgroundTheme::Original {
        band.themed_rgba_buffer = None;
        return;
    }
    let expected_hash =
        themed_rgba_content_hash(band.rgba_buffer.content_hash, eff, preserve_images);
    let already_ready = band
        .themed_rgba_buffer
        .as_ref()
        .is_some_and(|(t, keep, b)| {
            *t == eff && *keep == preserve_images && b.content_hash == expected_hash
        });
    if !already_ready {
        let recolored = recolor_rgba_for_theme(&band.rgba_buffer.pixels, eff, preserve_images);
        if let Some(buf) = RgbaPageBuffer::new(
            band.rgba_buffer.width,
            band.rgba_buffer.height,
            expected_hash,
            recolored,
        ) {
            band.set_themed_rgba(eff, preserve_images, buf);
        }
    }
}

/// Non-blocking [`ImageSrc`] resolver for a high-DPI [`RenderedPageBand`].
fn resolve_themed_band_image_src(
    band: &RenderedPageBand,
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
    preserve_images: bool,
    band_cache: &RgbaImageSrcCache,
) -> ImageSrc {
    let eff = effective_preview_theme(bg_theme, dark_mode);
    if eff != PreviewBackgroundTheme::Original
        && let Some((t, keep, tbuf)) = band.themed_rgba_buffer.as_ref()
        && *t == eff
        && *keep == preserve_images
    {
        return band_cache.get_or_insert(band.page_index, tbuf);
    }
    band_cache.get_or_insert(band.page_index, &band.rgba_buffer)
}

/// Returns `true` when `band` temporarily needs CSS dark-mode inversion while its worker-recolored
/// buffer is being built.
fn themed_band_needs_css_dark_invert(
    band: &RenderedPageBand,
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
    preserve_images: bool,
) -> bool {
    let eff = effective_preview_theme(bg_theme, dark_mode);
    if !eff.is_dark() {
        return false;
    }
    !band
        .themed_rgba_buffer
        .as_ref()
        .is_some_and(|(t, keep, _)| *t == eff && *keep == preserve_images)
}

fn ensure_themed_png(
    png_path: &Path,
    bg_theme: PreviewBackgroundTheme,
    preserve_images: bool,
) -> Option<PathBuf> {
    let sidecar = themed_png_sidecar_path(png_path, bg_theme, preserve_images);
    if sidecar.is_file() {
        return Some(sidecar);
    }
    let bytes = std::fs::read(png_path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let recolored = recolor_png_for_theme(&bytes, bg_theme, preserve_images)?;
    std::fs::write(&sidecar, &recolored).ok()?;
    Some(sidecar)
}

/// Resolves the active effective [`PreviewBackgroundTheme`] combining explicit background palette
/// selection and the quick dark-mode toggle.
#[must_use]
fn effective_preview_theme(
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
) -> PreviewBackgroundTheme {
    if bg_theme == PreviewBackgroundTheme::Original && dark_mode {
        PreviewBackgroundTheme::Dark
    } else {
        bg_theme
    }
}

/// Non-blocking [`ImageSrc`] resolver for `page` under `(bg_theme, dark_mode, preserve_images)`:
///
/// - For in-process RGBA pages (`page.rgba_buffer.is_some()`): hands NSH a zero-PNG, zero-disk
///   [`ImageSrc::rgba`] cached by `(page_index, content_hash)` in `rgba_cache` so unchanged pages
///   hit NSH's Direct2D GPU bitmap cache with zero re-upload and zero UI-thread pixel work!
/// - For legacy subprocess disk PNG/SVG pages: falls back seamlessly to `ImageSrc::from(uri)`.
fn resolve_themed_page_image_src(
    page: &RenderedTypstPage,
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
    preserve_images: bool,
    rgba_cache: &RgbaImageSrcCache,
) -> ImageSrc {
    let eff = effective_preview_theme(bg_theme, dark_mode);
    if eff == PreviewBackgroundTheme::Original {
        if let Some(buf) = page.rgba_buffer.as_ref() {
            return rgba_cache.get_or_insert(page.page_index, buf);
        }
        return ImageSrc::from(page.image_source_uri(false));
    }
    if let Some((t, keep, tbuf)) = page.themed_rgba_buffer.as_ref()
        && *t == eff
        && *keep == preserve_images
    {
        return rgba_cache.get_or_insert(page.page_index, tbuf);
    }
    if let Some(buf) = page.rgba_buffer.as_ref() {
        return rgba_cache.get_or_insert(page.page_index, buf);
    }
    if page.is_file_png() {
        if let Some(path) = page.svg_path.as_deref() {
            let sidecar = themed_png_sidecar_path(path, eff, preserve_images);
            if sidecar.is_file() {
                return ImageSrc::from(sidecar.to_string_lossy().into_owned());
            }
        }
        return ImageSrc::from(page.image_source_uri(eff.is_dark()));
    }
    ImageSrc::from(page.image_source_uri(eff.is_dark()))
}

/// Fast non-decoding check for whether `page` needs NSH's CSS dark-mode inversion filter while
/// waiting for a background worker to attach its pre-recolored RGBA buffer / disk sidecar.
fn themed_page_needs_css_dark_invert(
    page: &RenderedTypstPage,
    bg_theme: PreviewBackgroundTheme,
    dark_mode: bool,
    preserve_images: bool,
) -> bool {
    let eff = effective_preview_theme(bg_theme, dark_mode);
    if !eff.is_dark() {
        return false;
    }
    if page.is_rgba() {
        let ready = page
            .themed_rgba_buffer
            .as_ref()
            .is_some_and(|(t, keep, _)| *t == eff && *keep == preserve_images);
        return !ready;
    }
    if !page.is_file_png() {
        return false;
    }
    if let Some(path) = page.svg_path.as_deref()
        && (themed_png_sidecar_path(path, eff, preserve_images).is_file()
            || (preserve_images && preserved_dark_sidecar_path(path).is_file()))
    {
        return false;
    }
    true
}

/// Reactive signals driving the right-side Typst Live Preview pane, top/bottom toolbar strips,
/// in-preview search, visual SyncTeX jump flash, and pop-out preview window.
#[derive(Clone, Copy)]
pub(crate) struct TypstPreviewSignals {
    pub live_state: Signal<TypstLiveState>,
    pub zoom_percent: Signal<u32>,
    pub zoom_f32: Signal<f32>,
    pub fit_width_active: Signal<bool>,
    pub preview_scroll_y: Signal<f32>,
    pub preview_dark: Signal<bool>,
    pub bg_theme: Signal<PreviewBackgroundTheme>,
    pub bg_picker_open: Signal<bool>,
    pub preserve_images_in_dark: Signal<bool>,
    pub slide_mode: Signal<bool>,
    pub icon_size_px: Signal<u16>,
    pub pinned_main: Signal<Option<String>>,
    pub typst_path_input: Signal<String>,
    pub tinymist_path_input: Signal<String>,
    pub selection: Signal<PreviewSelectionState>,
    pub jump_flash: Signal<Option<PreviewJumpFlash>>,
    pub search: Signal<PreviewSearchState>,
    pub layout_split: Signal<PreviewLayoutSplit>,
    pub goto_page_input: Signal<String>,
    pub current_page: Signal<usize>,
    pub viewport_size: Signal<(f32, f32)>,
    pub smooth_scrolling: Signal<bool>,
    pub last_user_scroll_at: Signal<Option<std::time::Instant>>,
    pub scroll_ref: ElementRef,
}

/// Renders the compact Preview Toolbar Icon Groups `(8)` & `(9)` plus Fit Width, Fit Page,
/// Preview Search, Pop-Out Window, Present Slides, and Layout Mode Cycle controls.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_top_toolbar_controls(
    sigs: TypstPreviewSignals,
    on_toggle_dark: impl Fn() + Copy + 'static,
    on_fit_width: impl Fn() + Copy + 'static,
    on_fit_page: impl Fn() + Copy + 'static,
    on_pop_out: impl Fn() + Copy + 'static,
    on_start_present: impl Fn() + Copy + 'static,
    on_cycle_layout: impl Fn() + Copy + 'static,
    on_toggle_html_mode: impl Fn() + Copy + 'static,
    on_toggle_pin: impl Fn() + Copy + 'static,
    on_open_assist: impl Fn() + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_export_pdf: impl Fn() + Copy + 'static,
    on_recompile: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live_state = sigs.live_state;
    let zoom_percent = sigs.zoom_percent;
    let zoom_f32 = sigs.zoom_f32;
    let fit_width_active = sigs.fit_width_active;
    let preview_dark = sigs.preview_dark;
    let bg_theme = sigs.bg_theme;
    let bg_picker_open = sigs.bg_picker_open;
    let slide_mode = sigs.slide_mode;
    let icon_size_px = sigs.icon_size_px;
    let pinned_main = sigs.pinned_main;
    let search = sigs.search;
    let layout_split = sigs.layout_split;
    let toolbar_icon_px = move || f32::from(icon_size_px.get()).clamp(14.0, 32.0);

    view()
        .test_id("typst-top-toolbar")
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink(0.0)
        // Group (8): Preview Background Palette, Dark Mode, Slide Mode, Zoom, Fit Width, Fit Page
        .child(
            view().test_id("typst-preview-bg-button").child(
                compact_toolbar_icon_button(
                    Icon::Palette,
                    toolbar_icon_px,
                    "Change Typst Preview Background Theme (Original, Soft Paper, Sepia, Dark, Charcoal, Espresso, OLED, High Contrast)",
                    move || {
                        bg_picker_open.get()
                            || bg_theme.get() != PreviewBackgroundTheme::Original
                    },
                    move || bg_picker_open.update(|open| *open = !*open),
                ),
            ),
        )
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
            Icon::BookOpen,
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
            move || {
                fit_width_active.set(false);
                zoom_percent.update(|z| *z = z.saturating_sub(15).max(50));
            },
        ))
        .child(
            button()
                .accessibility_label("Reset Preview Zoom to 100%")
                .tooltip(bar_tooltip("Reset Preview Zoom to 100%"))
                .on_press(move || {
                    fit_width_active.set(false);
                    zoom_percent.set(100);
                })
                .cursor(Cursor::Pointer)
                .h(px(30.0))
                .px(px(6.0))
                .rounded(move || theme().radius * 0.55)
                .border_curve(BorderCurve::Continuous)
                .items_center()
                .justify_center()
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text(move || format!("{}%", zoom_f32.get().round() as u32))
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
            move || {
                fit_width_active.set(false);
                zoom_percent.update(|z| *z = (*z + 15).min(300));
            },
        ))
        .child(compact_toolbar_icon_button(
            Icon::Maximize,
            toolbar_icon_px,
            "Fit Preview Page to Width (Default)",
            move || fit_width_active.get(),
            on_fit_width,
        ))
        .child(compact_toolbar_icon_button(
            Icon::FileText,
            toolbar_icon_px,
            "Fit Whole Preview Page in Viewport",
            move || false,
            on_fit_page,
        ))
        // Subtle vertical divider between Zoom/Fit and Preview Modes
        .child(
            view()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(2.0))
                .bg(move || theme().border),
        )
        // Preview Power Controls: Search, Pop-Out Window, Present Slides, Layout Split Cycle
        .child(compact_toolbar_icon_button(
            Icon::Search,
            toolbar_icon_px,
            "Search Text in Preview",
            move || search.with(|s| s.open),
            move || {
                search.update(|s| {
                    s.open = !s.open;
                    if !s.open {
                        s.matches.clear();
                    }
                });
            },
        ))
        .child(compact_toolbar_icon_button(
            Icon::Layers,
            toolbar_icon_px,
            "Pop-Out Preview Window",
            move || false,
            on_pop_out,
        ))
        .child(compact_toolbar_icon_button(
            Icon::Presentation,
            toolbar_icon_px,
            "Start Full-Screen Slide Presentation",
            move || false,
            on_start_present,
        ))
        .child(
            button()
                .accessibility_label("Cycle Editor / Preview Layout Mode")
                .tooltip(bar_tooltip("Cycle Editor / Preview Layout Mode"))
                .on_press(on_cycle_layout)
                .cursor(Cursor::Pointer)
                .h(px(30.0))
                .px(px(7.0))
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius * 0.55)
                .border_curve(BorderCurve::Continuous)
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_sized(Icon::LayoutGrid, toolbar_icon_px))
                .child(
                    text(move || layout_split.get().label())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                ),
        )
        .child({
            let is_html = move || live_state.with(|s| s.html_preview_mode);
            button()
                .test_id("typst-html-preview-toggle")
                .accessibility_label("Toggle Live Typst HTML Preview Mode (Ctrl+Alt+H)")
                .tooltip(bar_tooltip(
                    "Toggle Live Typst HTML / Paged Preview (Ctrl+Alt+H)",
                ))
                .selected(is_html)
                .on_press(on_toggle_html_mode)
                .cursor(Cursor::Pointer)
                .h(px(30.0))
                .px(px(7.0))
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius * 0.55)
                .border_curve(BorderCurve::Continuous)
                .bg(move || {
                    if is_html() {
                        theme().primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_html() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().sidebar_accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    text(move || if is_html() { "HTML" } else { "Paged" })
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if is_html() {
                                theme().primary_foreground
                            } else {
                                theme().foreground
                            }
                        }),
                )
        })
        // Subtle vertical divider before Group (9)
        .child(
            view()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(2.0))
                .bg(move || theme().border),
        )
        // Group (9): Pin Main, Typst Assist, Format, Export PDF, Refresh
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

/// Renders the Typst Live Preview status items in the bottom status bar `(5)`:
/// title badge, compile status pill, clickable `N diag` badge, clickable `Pg X / Y` page jump
/// control, selection copy pill, `Paths`, and `Untile`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_bottom_status_strip(
    sigs: TypstPreviewSignals,
    on_copy_preview_sel: impl Fn() + Copy + 'static,
    on_click_diagnostics: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
    on_untile: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live_state = sigs.live_state;
    let selection = sigs.selection;
    let current_page = sigs.current_page;
    let goto_page_input = sigs.goto_page_input;
    let zoom_f32 = sigs.zoom_f32;
    let slide_mode = sigs.slide_mode;
    let jump_flash = sigs.jump_flash;
    let smooth_scrolling = sigs.smooth_scrolling;
    let scroll_ref = sigs.scroll_ref;

    let goto_open = signal(false);

    let submit_page_jump = move |raw: &str| {
        let total = live_state.with_untracked(|s| s.pages.len());
        if total == 0 {
            goto_open.set(false);
            return;
        }
        if let Ok(parsed) = raw.trim().parse::<usize>() {
            let target_idx = parsed.clamp(1, total) - 1;
            let y = live_state.with_untracked(|st| {
                compute_page_scroll_y_f32(
                    &st.pages,
                    target_idx,
                    0.0,
                    zoom_f32.get_untracked(),
                    slide_mode.get_untracked(),
                )
            });
            scroll_ref.scroll_to(point(px(0.0), px(y)), smooth_scrolling.get_untracked());
            current_page.set(target_idx);
            let next_seq = jump_flash
                .get_untracked()
                .map_or(1, |f| f.seq.saturating_add(1));
            jump_flash.set(Some(PreviewJumpFlash {
                page_index: target_idx,
                y_pt: 24.0,
                seq: next_seq,
            }));
        }
        goto_open.set(false);
    };

    view()
        .test_id("typst-bottom-status")
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink(0.0)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .tooltip(top_tooltip("Typst Live Preview (Tinymist Sync)"))
                .child(icon_view(Icon::BookOpen, 12.0))
                .child(
                    text("Typst")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        // Primary compile telemetry badge (click opens diagnostics if compile errored with 0 pages)
        .child(when(
            move || live_state.with(|s| !s.pages.is_empty() || s.error_text.is_none()),
            move || {
                pill_badge(move || {
                    live_state.with(|s| {
                        if s.compiling && s.pages.is_empty() {
                            "Compiling...".to_owned()
                        } else if !s.pages.is_empty() {
                            let mode = if s.watch_active { "live" } else { "ok" };
                            format!("{}p | {}ms | {mode}", s.pages.len(), s.compile_time_ms)
                        } else if s.detected_typst.is_some() {
                            "Ready".to_owned()
                        } else {
                            "No Typst".to_owned()
                        }
                    })
                })
            },
        ))
        // Clickable `N diag` badge whenever compiler errors or warnings exist
        .child(when(
            move || live_state.with(|s| !s.diagnostic_lines.is_empty() || s.error_text.is_some()),
            move || {
                button()
                    .test_id("typst-diag-badge")
                    .accessibility_label("Jump to First Typst Diagnostic")
                    .tooltip(top_tooltip("Jump to First Typst Diagnostic"))
                    .on_press(on_click_diagnostics)
                    .cursor(Cursor::Pointer)
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(move || theme().radius * 0.5)
                    .border_curve(BorderCurve::Continuous)
                    .bg(move || theme().destructive.opacity(0.14))
                    .border_1()
                    .border_color(move || theme().destructive.opacity(0.45))
                    .hover(|s| s.bg(move || theme().destructive.opacity(0.24)))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(move || {
                            live_state.with(|s| {
                                let n = s.diagnostic_lines.len().max(1);
                                format!("{n} diag")
                            })
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().destructive),
                    )
            },
        ))
        // Compact clickable Page Jump pill (`Pg X / Y`) or inline numeric jump box
        .child(when(
            move || !goto_open.get() && live_state.with(|s| !s.pages.is_empty()),
            move || {
                status_pill(
                    move || {
                        let total = live_state.with(|s| s.pages.len()).max(1);
                        let cur = (current_page.get() + 1).min(total);
                        format!("Pg {cur} / {total}")
                    },
                    "Jump to Preview Page Number",
                    move || {
                        let total = live_state.with_untracked(|s| s.pages.len()).max(1);
                        let cur = (current_page.get_untracked() + 1).min(total);
                        goto_page_input.set(cur.to_string());
                        goto_open.set(true);
                    },
                )
            },
        ))
        .child(when(
            move || goto_open.get(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(move || theme().secondary)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("Pg")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        input()
                            .value(move || goto_page_input.get())
                            .on_change(move |next: &str| goto_page_input.set(next.to_owned()))
                            .on_submit(submit_page_jump)
                            .placeholder("#")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
                            .auto_correct(false)
                            .auto_focus(true)
                            .w(px(44.0))
                            .h(px(20.0))
                            .px(px(4.0))
                            .text_xs()
                            .text_color(move || theme().foreground),
                    )
                    .child(status_pill("Go", "Jump to entered page", move || {
                        let val = goto_page_input.get_untracked();
                        submit_page_jump(&val);
                    }))
                    .child(close_x_button_placed(
                        "Cancel page jump",
                        18.0,
                        10.0,
                        4.0,
                        Placement::Top,
                        move || goto_open.set(false),
                    ))
            },
        ))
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
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_live_preview_pane(
    sigs: TypstPreviewSignals,
    on_click_sync: impl Fn(usize, f32, f32) + Copy + 'static,
    on_open_external_url: impl Fn(String) + Copy + 'static,
    on_zoom_settled: impl Fn(PreviewRasterRequest) + Copy + 'static,
    on_request_text_layers: impl Fn() + Copy + 'static,
    on_save_paths: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    render_preview_viewport_core(
        sigs,
        on_click_sync,
        on_open_external_url,
        on_zoom_settled,
        on_request_text_layers,
        on_save_paths,
        on_open_settings,
    )
}

/// Core virtualized smooth-scrolling Typst preview viewport shared between the main tiled pane
/// and the detached Pop-Out Preview window.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn render_preview_viewport_core(
    sigs: TypstPreviewSignals,
    on_click_sync: impl Fn(usize, f32, f32) + Copy + 'static,
    on_open_external_url: impl Fn(String) + Copy + 'static,
    on_zoom_settled: impl Fn(PreviewRasterRequest) + Copy + 'static,
    on_request_text_layers: impl Fn() + Copy + 'static,
    on_save_paths: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live_state = sigs.live_state;
    let zoom_percent = sigs.zoom_percent;
    let zoom_f32 = sigs.zoom_f32;
    let fit_width_active = sigs.fit_width_active;
    let preview_scroll_y = sigs.preview_scroll_y;
    let preview_dark = sigs.preview_dark;
    let bg_theme = sigs.bg_theme;
    let bg_picker_open = sigs.bg_picker_open;
    let preserve_images_in_dark = sigs.preserve_images_in_dark;
    let slide_mode = sigs.slide_mode;
    let selection = sigs.selection;
    let jump_flash = sigs.jump_flash;
    let search = sigs.search;
    let current_page = sigs.current_page;
    let viewport_size = sigs.viewport_size;
    let smooth_scrolling = sigs.smooth_scrolling;
    let last_user_scroll_at = sigs.last_user_scroll_at;
    let scroll_ref = sigs.scroll_ref;

    // Non-reactive scroll metrics + change-gated `visible_window`: `on_scroll` NEVER triggers
    // reactive re-evaluations per pixel; it only notifies when the visible `[lo, hi]` page window
    // or active page index crosses a page boundary (~0.5 Hz instead of 120 Hz!).
    let last_scroll_y = Rc::new(Cell::new(preview_scroll_y.get_untracked().max(0.0)));
    let last_viewport_h = Rc::new(Cell::new(760.0_f32));
    let zoom_virtual_scroll_y: Rc<Cell<Option<f32>>> = Rc::new(Cell::new(None));
    let visible_window: Signal<(usize, usize)> = signal((0, VIRTUAL_OVERSCAN_PAGES + 2));
    let total_pages = computed(move || live_state.with(|s| s.pages.len()));
    let has_pages = computed(move || total_pages.get() > 0);
    let themed_sidecar_rev: Signal<u64> = signal(0);
    let rgba_src_cache = RgbaImageSrcCache::default();
    let band_src_cache = RgbaImageSrcCache::default();
    let band_scroll_seq: Rc<Cell<u64>> = Rc::new(Cell::new(0));
    let band_timer_active: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let last_dpr_x100: Rc<Cell<u32>> =
        Rc::new(Cell::new((effective_preview_dpr() * 100.0).round() as u32));

    let build_raster_req = {
        let sy_cell = Rc::clone(&last_scroll_y);
        let vh_cell = Rc::clone(&last_viewport_h);
        move |lo: usize, hi: usize, zoom_pct: f32| -> PreviewRasterRequest {
            let sm = slide_mode.get_untracked();
            let dpr = effective_preview_dpr();
            let sy = sy_cell.get();
            let vh = vh_cell.get();
            let (page_w_pt, bands) = live_state.with_untracked(|st| {
                let w_pt = st
                    .pages
                    .get(lo)
                    .or_else(|| st.pages.first())
                    .map_or(595.28, RenderedTypstPage::width_pt);
                let exact = exact_preview_pixel_per_pt(zoom_pct, w_pt, sm, dpr);
                let bands = if exact > PREVIEW_BAND_THRESHOLD_SCALE {
                    visible_page_bands_pt(&st.pages, sy, vh, zoom_pct, sm)
                } else {
                    Vec::new()
                };
                (w_pt, bands)
            });
            let exact_scale = exact_preview_pixel_per_pt(zoom_pct, page_w_pt, sm, dpr);
            let base_scale = preview_base_scale_for(exact_scale);
            PreviewRasterRequest {
                lo,
                hi,
                base_scale,
                exact_scale,
                bands,
            }
        }
    };

    // Evict off-screen `ImageSrc::rgba` cache entries (both base pages and high-DPI bands)
    // whenever the visible page window scrolls so NSH immediately releases GPU Direct2D bitmaps
    // for off-screen pages, AND pre-recolor visible pages + crisp bands OFF the UI thread whenever
    // the background theme changes (~1 ms).
    {
        let cache_for_effect = rgba_src_cache.clone();
        let band_cache_for_effect = band_src_cache.clone();
        effect(move || {
            let theme_now = bg_theme.get();
            let dark_now = preview_dark.get();
            let keep_img = preserve_images_in_dark.get();
            let (lo, hi) = visible_window.get();
            cache_for_effect.retain_visible(lo, hi);
            band_cache_for_effect.retain_visible(lo, hi);
            let eff = effective_preview_theme(theme_now, dark_now);
            if eff == PreviewBackgroundTheme::Original {
                return;
            }
            let (missing_rgba, missing_bands, missing_png) = live_state.with(|s| {
                if s.pages.is_empty() {
                    return (
                        Vec::<(usize, RgbaPageBuffer)>::new(),
                        Vec::<(usize, RgbaPageBuffer)>::new(),
                        Vec::<PathBuf>::new(),
                    );
                }
                let max_i = s.pages.len().saturating_sub(1);
                let mut rgba_jobs = Vec::new();
                let mut band_jobs = Vec::new();
                let mut png_jobs = Vec::new();
                for idx in lo..=hi.min(max_i) {
                    let Some(p) = s.pages.get(idx) else {
                        continue;
                    };
                    if let Some(base) = p.rgba_buffer.as_ref() {
                        let expected_hash =
                            themed_rgba_content_hash(base.content_hash, eff, keep_img);
                        let ready = p.themed_rgba_buffer.as_ref().is_some_and(|(t, k, b)| {
                            *t == eff && *k == keep_img && b.content_hash == expected_hash
                        });
                        if !ready {
                            rgba_jobs.push((idx, base.clone()));
                        }
                    } else if p.is_file_png()
                        && let Some(path) = p.svg_path.as_deref()
                        && !themed_png_sidecar_path(path, eff, keep_img).is_file()
                    {
                        png_jobs.push(path.to_path_buf());
                    }
                    if let Some(band) = p.crisp_band.as_ref() {
                        let expected_hash =
                            themed_rgba_content_hash(band.rgba_buffer.content_hash, eff, keep_img);
                        let ready = band.themed_rgba_buffer.as_ref().is_some_and(|(t, k, b)| {
                            *t == eff && *k == keep_img && b.content_hash == expected_hash
                        });
                        if !ready {
                            band_jobs.push((idx, band.rgba_buffer.clone()));
                        }
                    }
                }
                (rgba_jobs, band_jobs, png_jobs)
            });
            if missing_rgba.is_empty() && missing_bands.is_empty() && missing_png.is_empty() {
                return;
            }
            spawn(async move {
                let (recolored_rgba, recolored_bands, png_count) = blocking(move || {
                    let mut out_rgba = Vec::with_capacity(missing_rgba.len());
                    for (idx, base) in missing_rgba {
                        let t_hash = themed_rgba_content_hash(base.content_hash, eff, keep_img);
                        let pixels = recolor_rgba_for_theme(&base.pixels, eff, keep_img);
                        if let Some(tbuf) =
                            RgbaPageBuffer::new(base.width, base.height, t_hash, pixels)
                        {
                            out_rgba.push((idx, base.content_hash, tbuf));
                        }
                    }
                    let mut out_bands = Vec::with_capacity(missing_bands.len());
                    for (idx, base) in missing_bands {
                        let t_hash = themed_rgba_content_hash(base.content_hash, eff, keep_img);
                        let pixels = recolor_rgba_for_theme(&base.pixels, eff, keep_img);
                        if let Some(tbuf) =
                            RgbaPageBuffer::new(base.width, base.height, t_hash, pixels)
                        {
                            out_bands.push((idx, base.content_hash, tbuf));
                        }
                    }
                    let mut count = 0usize;
                    for path in missing_png {
                        if ensure_themed_png(&path, eff, keep_img).is_some() {
                            count += 1;
                        }
                    }
                    (out_rgba, out_bands, count)
                })
                .await
                .unwrap_or_default();

                let mut changed = png_count > 0;
                if !recolored_rgba.is_empty() || !recolored_bands.is_empty() {
                    live_state.update(|st| {
                        for (idx, base_hash, tbuf) in recolored_rgba {
                            if let Some(slot) = st.pages.get_mut(idx)
                                && slot
                                    .rgba_buffer
                                    .as_ref()
                                    .is_some_and(|b| b.content_hash == base_hash)
                            {
                                slot.set_themed_rgba(eff, keep_img, tbuf);
                                changed = true;
                            }
                        }
                        for (idx, base_hash, tbuf) in recolored_bands {
                            if let Some(slot) = st.pages.get_mut(idx)
                                && let Some(band) = slot.crisp_band.as_mut()
                                && band.rgba_buffer.content_hash == base_hash
                            {
                                band.set_themed_rgba(eff, keep_img, tbuf);
                                changed = true;
                            }
                        }
                    });
                }
                if changed {
                    themed_sidecar_rev.update(|r| *r = r.wrapping_add(1));
                }
            });
        });
    }

    // True 120/240 Hz compositor-thread GPU zoom rig for the Typst preview:
    // During active `Ctrl+=` / `Ctrl+-` / `Ctrl+0` / `Ctrl+Wheel` zoom gestures, `gpu_zoom_scale`
    // springs smoothly on NSH's native `DwmFlush` compositor thread while `gpu_zoom_ty` pins the
    // viewport center in exact lockstep (`(scale - 1.0) * -anchor_cy`), performing ZERO per-frame
    // layout passes, ZERO `on_scroll` storms, and ZERO mid-zoom CPU rasterization. Once the
    // gesture settles (`GPU_ZOOM_SETTLE_DEBOUNCE_MS`), we commit `zoom_f32`, anchored scroll, and
    // a single crisp 1:1 HiDPI sharpen pass atomically.
    let gpu_zoom_scale = animated_value(1.0_f32);
    let gpu_zoom_neg_anchor_cy = animated_value(0.0_f32);
    let gpu_zoom_ty = gpu_zoom_scale.sub(1.0_f32).mul(&gpu_zoom_neg_anchor_cy);
    let target_zoom_pct = Rc::new(Cell::new(zoom_f32.get_untracked().clamp(50.0, 300.0)));
    let zoom_gesture_seq = Rc::new(Cell::new(0_u64));
    let zoom_gesture_active = Rc::new(Cell::new(false));

    let commit_preview_zoom_now = {
        let sy_ref = Rc::clone(&last_scroll_y);
        let virtual_sy_ref = Rc::clone(&zoom_virtual_scroll_y);
        let vh_ref = Rc::clone(&last_viewport_h);
        let active_ref = Rc::clone(&zoom_gesture_active);
        let target_ref = Rc::clone(&target_zoom_pct);
        let build_req_commit = build_raster_req.clone();
        move |final_pct: f32| {
            let clamped = final_pct.clamp(50.0, 300.0);
            target_ref.set(clamped);
            let prev_pct = zoom_f32.get_untracked();
            gpu_zoom_scale.set(1.0);
            if (clamped - prev_pct).abs() >= 0.05 {
                let base_sy = virtual_sy_ref.get().unwrap_or_else(|| sy_ref.get());
                let anchored = anchor_preview_scroll_y(base_sy, prev_pct, clamped, vh_ref.get());
                zoom_f32.set(clamped);
                sy_ref.set(anchored);
                scroll_ref.scroll_to(point(px(0.0), px(anchored)), false);
                if (anchored - preview_scroll_y.get_untracked()).abs() > 2.0 {
                    preview_scroll_y.set(anchored);
                }
            }
            virtual_sy_ref.set(None);
            active_ref.set(false);
            let settled_pct = zoom_f32.get_untracked();
            let (lo, hi) = visible_window.get_untracked();
            on_zoom_settled(build_req_commit(lo, hi, settled_pct));
        }
    };

    let animate_preview_zoom_to = {
        let sy_ref = Rc::clone(&last_scroll_y);
        let virtual_sy_ref = Rc::clone(&zoom_virtual_scroll_y);
        let vh_ref = Rc::clone(&last_viewport_h);
        let target_ref = Rc::clone(&target_zoom_pct);
        let seq_ref = Rc::clone(&zoom_gesture_seq);
        let active_ref = Rc::clone(&zoom_gesture_active);
        let commit_fn = commit_preview_zoom_now.clone();
        move |raw_target_pct: f32| {
            let target = raw_target_pct.clamp(50.0, 300.0);
            target_ref.set(target);
            if !active_ref.get() {
                let base_sy = sy_ref.get();
                virtual_sy_ref.set(Some(base_sy));
                let anchor_cy = (base_sy + vh_ref.get() * 0.5 - PREVIEW_OUTER_PAD_PX).max(0.0);
                gpu_zoom_neg_anchor_cy.set(-anchor_cy);
                active_ref.set(true);
            }
            let committed = zoom_f32.get_untracked().max(1.0);
            let ratio = (target / committed).clamp(0.45, 2.25);
            let seq = seq_ref.get().wrapping_add(1);
            seq_ref.set(seq);

            if (target - committed).abs() < PREVIEW_ZOOM_SNAP_PCT {
                gpu_zoom_scale.set(1.0);
                virtual_sy_ref.set(None);
                active_ref.set(false);
                return;
            }

            if ratio >= GPU_ZOOM_COMMIT_RATIO_HIGH || ratio <= GPU_ZOOM_COMMIT_RATIO_LOW {
                commit_fn(target);
                return;
            }

            let _ = gpu_zoom_scale.spring(ratio, gpu_zoom_spring());
            let seq_check = Rc::clone(&seq_ref);
            let target_read = Rc::clone(&target_ref);
            let commit_settle = commit_fn.clone();
            spawn(async move {
                timer(Duration::from_millis(GPU_ZOOM_SETTLE_DEBOUNCE_MS)).await;
                if seq_check.get() != seq {
                    return;
                }
                commit_settle(target_read.get());
            });
        }
    };

    // Whenever Fit-Width mode is active (default on open, or toggled via Fit Width button),
    // automatically snap the preview zoom to fill the available viewport width whenever the
    // viewport resizes (window resize, sidebar drag, or editor/preview splitter drag) or when
    // the first compiled page arrives, directly snapping `zoom_f32` without running the
    // scroll-anchoring pump so the page never bounces, and memoizing `has_pages` so lazy
    // off-screen page rasterization never wakes this effect during scrolling.
    {
        let target_fit = Rc::clone(&target_zoom_pct);
        let seq_fit = Rc::clone(&zoom_gesture_seq);
        let active_fit = Rc::clone(&zoom_gesture_active);
        let virtual_sy_fit = Rc::clone(&zoom_virtual_scroll_y);
        let build_req_fit = build_raster_req.clone();
        effect(move || {
            if !fit_width_active.get() || !has_pages.get() {
                return;
            }
            let (vw, _) = viewport_size.get();
            let sm = slide_mode.get();
            if vw < 140.0 {
                return;
            }
            let target = compute_fit_width_zoom_for_viewport(vw, sm);
            let cur = zoom_f32.get_untracked();
            if (target - cur).abs() >= 1.5 {
                seq_fit.set(seq_fit.get().wrapping_add(1));
                target_fit.set(target);
                active_fit.set(false);
                gpu_zoom_scale.set(1.0);
                virtual_sy_fit.set(None);
                zoom_f32.set(target);
                let rounded = target.round().clamp(50.0, 300.0) as u32;
                if zoom_percent.get_untracked() != rounded {
                    zoom_percent.set(rounded);
                }
                let (lo, hi) = visible_window.get_untracked();
                on_zoom_settled(build_req_fit(lo, hi, target));
            }
        });
    }

    // Whenever discrete `zoom_percent` changes (toolbar +/- / Fit Page / shortcuts) while
    // Fit-Width is inactive, smoothly spring the GPU zoom scale toward the new target without
    // fighting fractional Fit-Width targets or active `Ctrl + Wheel` nudges.
    {
        let target_eff = Rc::clone(&target_zoom_pct);
        let active_eff = Rc::clone(&zoom_gesture_active);
        let animate_eff = animate_preview_zoom_to.clone();
        effect(move || {
            let target = zoom_percent.get() as f32;
            if fit_width_active.get_untracked() {
                return;
            }
            let already_headed_there =
                active_eff.get() && (target_eff.get().round() - target).abs() < 0.5;
            if already_headed_there {
                return;
            }
            let cur = zoom_f32.get_untracked();
            if (target - cur).abs() >= PREVIEW_ZOOM_SNAP_PCT {
                animate_eff(target);
            }
        });
    }

    // Auto-clear SyncTeX jump flash after 1.6s unless superseded by a newer jump sequence.
    effect(move || {
        if let Some(flash) = jump_flash.get() {
            let expected_seq = flash.seq;
            spawn(async move {
                timer(Duration::from_millis(1600)).await;
                if jump_flash
                    .get_untracked()
                    .is_some_and(|cur| cur.seq == expected_seq)
                {
                    jump_flash.set(None);
                }
            });
        }
    });

    // Helper to smoothly scroll the preview viewport to a matched search rectangle.
    let scroll_to_rect = move |rect: SelectionHighlightRect| {
        let y = live_state.with_untracked(|st| {
            compute_page_scroll_y_f32(
                &st.pages,
                rect.page_index,
                rect.y_pt,
                zoom_f32.get_untracked(),
                slide_mode.get_untracked(),
            )
        });
        scroll_ref.scroll_to(point(px(0.0), px(y)), smooth_scrolling.get_untracked());
        if current_page.get_untracked() != rect.page_index {
            current_page.set(rect.page_index);
        }
    };

    // Re-run active preview search whenever PDF text layers finish loading asynchronously.
    effect(move || {
        let layer_count = live_state.with(|st| st.text_layers.len());
        if layer_count == 0 {
            return;
        }
        let should_refresh = search.with_untracked(|s| s.open && !s.query.trim().is_empty());
        if should_refresh {
            let layers = live_state.with_untracked(|st| st.text_layers.clone());
            search.update(|s| s.refresh_matches(&layers));
        }
    });

    let refresh_window = {
        let sy_cell = Rc::clone(&last_scroll_y);
        let vh_cell = Rc::clone(&last_viewport_h);
        move || {
            let z = zoom_f32.get_untracked();
            let sm = slide_mode.get_untracked();
            let sy = sy_cell.get();
            let vh = vh_cell.get();
            let (next_win, next_cur) = live_state.with_untracked(|s| {
                (
                    visible_page_window_f32(&s.pages, sy, vh, z, sm),
                    current_page_at_scroll_y(&s.pages, sy, vh, z, sm),
                )
            });
            if visible_window.get_untracked() != next_win {
                visible_window.set(next_win);
            }
            if current_page.get_untracked() != next_cur {
                current_page.set(next_cur);
            }
        }
    };

    // Recompute the visible page window whenever the page count, fractional zoom, or slide mode changes.
    {
        let sy_cell = Rc::clone(&last_scroll_y);
        let vh_cell = Rc::clone(&last_viewport_h);
        effect(move || {
            let z = zoom_f32.get();
            let sm = slide_mode.get();
            let sy = sy_cell.get();
            let vh = vh_cell.get();
            let next = live_state.with(|s| visible_page_window_f32(&s.pages, sy, vh, z, sm));
            if visible_window.get_untracked() != next {
                visible_window.set(next);
            }
        });
    }

    // Lazily rasterize any un-rendered placeholder pages OR missing high-DPI viewport bands as
    // soon as they scroll into view or arrive from a fresh compile. `on_zoom_settled` routes into
    // the root-owned single-flight worker so effect re-runs never cancel in-flight rasterization!
    {
        let build_req_lazy = build_raster_req.clone();
        let active_lazy = Rc::clone(&zoom_gesture_active);
        effect(move || {
            let (lo, hi) = visible_window.get();
            if active_lazy.get() {
                return;
            }
            let z = zoom_f32.get_untracked();
            let req = build_req_lazy(lo, hi, z);
            let target_band_bucket = (req.exact_scale * 100.0).round() as u32;
            let needs_raster = live_state.with(|s| {
                if s.pages.is_empty() || !s.in_process_active {
                    return false;
                }
                let max_i = s.pages.len().saturating_sub(1);
                let missing_base = (lo..=hi.min(max_i)).any(|idx| {
                    s.pages.get(idx).is_some_and(|p| {
                        !p.is_rendered()
                            || (p.width_px as f32 / p.width_pt().max(1.0)) + 0.15 < req.base_scale
                    })
                });
                if missing_base {
                    return true;
                }
                if req.exact_scale > PREVIEW_BAND_THRESHOLD_SCALE {
                    return req.bands.iter().any(|&(pg_idx, y0, y1)| {
                        s.pages.get(pg_idx).is_some_and(|p| {
                            !p.crisp_band.as_ref().is_some_and(|b| {
                                b.render_rev == p.render_rev && b.covers(y0, y1, target_band_bucket)
                            })
                        })
                    });
                }
                false
            });
            if needs_raster {
                on_zoom_settled(req);
            }
        });
    }

    // Re-sharpen visible pages & bands automatically whenever OS monitor DPI or app UI scale
    // changes (e.g. dragging the window between 100% and 150%/200% displays).
    {
        let dpr_cell = Rc::clone(&last_dpr_x100);
        let build_req_dpr = build_raster_req.clone();
        effect(move || {
            let dpr_now = (effective_preview_dpr() * 100.0).round() as u32;
            if dpr_now != dpr_cell.get() {
                dpr_cell.set(dpr_now);
                if has_pages.get_untracked() {
                    let (lo, hi) = visible_window.get_untracked();
                    let z = zoom_f32.get_untracked();
                    on_zoom_settled(build_req_dpr(lo, hi, z));
                }
            }
        });
    }

    let sy_on_scroll = Rc::clone(&last_scroll_y);
    let vh_on_scroll = Rc::clone(&last_viewport_h);
    let refresh_on_scroll = refresh_window.clone();
    let band_seq_on_scroll = Rc::clone(&band_scroll_seq);
    let band_timer_on_scroll = Rc::clone(&band_timer_active);
    let build_req_on_scroll = build_raster_req.clone();
    let vh_on_layout = Rc::clone(&last_viewport_h);
    let dpr_on_layout = Rc::clone(&last_dpr_x100);
    let build_req_on_layout = build_raster_req;
    let refresh_on_layout = refresh_window;
    let target_on_wheel = Rc::clone(&target_zoom_pct);
    let active_on_wheel = Rc::clone(&zoom_gesture_active);
    let seq_on_wheel = Rc::clone(&zoom_gesture_seq);
    let sy_on_wheel = Rc::clone(&last_scroll_y);
    let virtual_sy_on_wheel = Rc::clone(&zoom_virtual_scroll_y);
    let animate_on_wheel = animate_preview_zoom_to;
    let commit_on_wheel = commit_preview_zoom_now;
    let active_on_scroll = Rc::clone(&zoom_gesture_active);

    view()
        .test_id("typst-preview-viewport")
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .bg(move || {
            let eff = effective_preview_theme(bg_theme.get(), preview_dark.get());
            if eff == PreviewBackgroundTheme::Original {
                theme().sidebar
            } else {
                rgb_to_hsla(eff.palette().canvas).into()
            }
        })
        // Inline Preview Background / Reading-Theme Swatch Bar
        .child(when(
            move || bg_picker_open.get(),
            move || {
                let mut swatches = view()
                    .flex_1()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_1();
                for choice in PreviewBackgroundTheme::ALL {
                    let pal = choice.palette();
                    let paper_color = rgb_to_hsla(pal.paper);
                    let ink_color = rgb_to_hsla(pal.ink);
                    let is_active = move || {
                        effective_preview_theme(bg_theme.get(), preview_dark.get()) == choice
                    };
                    swatches = swatches.child(
                        button()
                            .test_id(format!("preview-bg-swatch-{}", choice.id()).as_str())
                            .accessibility_label(format!("Preview Background: {}", choice.label()))
                            .tooltip(bar_tooltip(format!(
                                "Set Typst preview background to {}",
                                choice.label()
                            )))
                            .selected(is_active)
                            .on_press(move || {
                                bg_theme.set(choice);
                                preview_dark.set(choice.is_dark());
                            })
                            .cursor(Cursor::Pointer)
                            .h(px(28.0))
                            .pl(px(4.0))
                            .pr(px(8.0))
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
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
                                    theme().background
                                } else {
                                    theme().secondary
                                }
                            })
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(paper_color)
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        text("A")
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(ink_color),
                                    ),
                            )
                            .child(
                                text(choice.label())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            ),
                    );
                }

                view()
                    .test_id("typst-preview-bg-bar")
                    .px(px(10.0))
                    .py(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(move || theme().popover)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(icon_view(Icon::Palette, 16.0))
                    .child(swatches)
                    .child(
                        button()
                            .accessibility_label("Keep Photos & Charts Un-tinted")
                            .tooltip(bar_tooltip(
                                "Preserve photographic and chart colors on tinted or dark preview backgrounds",
                            ))
                            .selected(move || preserve_images_in_dark.get())
                            .on_press(move || preserve_images_in_dark.update(|v| *v = !*v))
                            .cursor(Cursor::Pointer)
                            .h(px(26.0))
                            .px(px(8.0))
                            .rounded(px(5.0))
                            .border_curve(BorderCurve::Continuous)
                            .border_1()
                            .border_color(move || {
                                if preserve_images_in_dark.get() {
                                    theme().primary
                                } else {
                                    theme().border
                                }
                            })
                            .bg(move || {
                                if preserve_images_in_dark.get() {
                                    theme().secondary
                                } else {
                                    theme().background
                                }
                            })
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text(move || {
                                    if preserve_images_in_dark.get() {
                                        "Images: Keep"
                                    } else {
                                        "Images: Tint"
                                    }
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                            ),
                    )
                    .child(close_x_button(
                        "Close Preview Background Picker",
                        24.0,
                        13.0,
                        5.0,
                        move || bg_picker_open.set(false),
                    ))
            },
        ))
        // Inline Preview Full-Text Search Bar (shown when `search.open` is true)
        .child(when(
            move || search.with(|s| s.open),
            move || {
                view()
                    .test_id("typst-preview-search-bar")
                    .px(px(10.0))
                    .py(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(move || theme().popover)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(icon_view(Icon::Search, 14.0))
                    .child(
                        input()
                            .auto_correct(false)
                            .value(move || search.with(|s| s.query.clone()))
                            .on_change(move |next: &str| {
                                let has_layers =
                                    live_state.with_untracked(|st| !st.text_layers.is_empty());
                                if !has_layers && !next.trim().is_empty() {
                                    on_request_text_layers();
                                }
                                let layers =
                                    live_state.with_untracked(|st| st.text_layers.clone());
                                let mut first_hit = None;
                                search.update(|s| {
                                    s.set_query(next.to_owned(), &layers);
                                    first_hit = s.active_match();
                                });
                                if let Some(hit) = first_hit {
                                    scroll_to_rect(hit);
                                }
                            })
                            .on_submit(move |_: &str| {
                                let mut hit = None;
                                search.update(|s| {
                                    hit = s.next_match();
                                });
                                if let Some(rect) = hit {
                                    scroll_to_rect(rect);
                                }
                            })
                            .placeholder("Search text in preview...")
                            .placeholder_color(|| color(theme().muted_foreground))
                            .caret_color(|| color(theme().primary))
                            .auto_focus(true)
                            .flex_1()
                            .h(px(26.0))
                            .px(px(8.0))
                            .text_xs()
                            .text_color(move || theme().foreground),
                    )
                    .child(pill_badge(move || {
                        search.with(|s| {
                            if s.query.trim().is_empty() {
                                "0 / 0".to_owned()
                            } else {
                                s.match_counter_label()
                            }
                        })
                    }))
                    .child(action_button("Prev", ButtonVariant::Secondary, move || {
                        let mut hit = None;
                        search.update(|s| {
                            hit = s.prev_match();
                        });
                        if let Some(rect) = hit {
                            scroll_to_rect(rect);
                        }
                    }))
                    .child(action_button("Next", ButtonVariant::Secondary, move || {
                        let mut hit = None;
                        search.update(|s| {
                            hit = s.next_match();
                        });
                        if let Some(rect) = hit {
                            scroll_to_rect(rect);
                        }
                    }))
                    .child(close_x_button(
                        "Close Preview Search",
                        22.0,
                        12.0,
                        5.0,
                        move || {
                            search.update(|s| {
                                s.open = false;
                                s.matches.clear();
                            });
                        },
                    ))
            },
        ))
        // Continuous Smooth-Scrolling Output Document Viewport (supports Ctrl+Mouse Wheel smooth zoom!)
        .child(
            scroll()
                .element_ref(&scroll_ref)
                .smooth_wheel(move || smooth_scrolling.get())
                .flex_1()
                .on_scroll(move |e: &ScrollEvent| {
                    let sy = e.offset.y.0;
                    sy_on_scroll.set(sy);
                    if (sy - preview_scroll_y.get_untracked()).abs() > 2.0 {
                        preview_scroll_y.set(sy);
                    }
                    if e.size.height.0 > 0.0 {
                        vh_on_scroll.set(e.size.height.0);
                    }
                    refresh_on_scroll();
                    if active_on_scroll.get() {
                        return;
                    }
                    // Coalesced 80ms scroll-settle refresh for high-zoom 1:1 HiDPI viewport bands:
                    // at most ONE timer task exists during continuous wheel scrolling, and micro-
                    // scrolls inside the ±180 DIP cushion trigger zero re-rasterization.
                    band_seq_on_scroll.set(band_seq_on_scroll.get().wrapping_add(1));
                    if !band_timer_on_scroll.get() {
                        band_timer_on_scroll.set(true);
                        let seq_cell = Rc::clone(&band_seq_on_scroll);
                        let active_cell = Rc::clone(&band_timer_on_scroll);
                        let build_req = build_req_on_scroll.clone();
                        spawn(async move {
                            loop {
                                let expected = seq_cell.get();
                                timer(Duration::from_millis(80)).await;
                                if seq_cell.get() == expected {
                                    break;
                                }
                            }
                            active_cell.set(false);
                            let (lo, hi) = visible_window.get_untracked();
                            let z = zoom_f32.get_untracked();
                            let req = build_req(lo, hi, z);
                            if req.exact_scale <= PREVIEW_BAND_THRESHOLD_SCALE
                                || req.bands.is_empty()
                            {
                                return;
                            }
                            let target_bucket = (req.exact_scale * 100.0).round() as u32;
                            let needs_band = live_state.with_untracked(|s| {
                                s.in_process_active
                                    && req.bands.iter().any(|&(pg_idx, y0, y1)| {
                                        s.pages.get(pg_idx).is_some_and(|p| {
                                            !p.crisp_band.as_ref().is_some_and(|b| {
                                                b.render_rev == p.render_rev
                                                    && b.covers(y0, y1, target_bucket)
                                            })
                                        })
                                    })
                            });
                            if needs_band {
                                on_zoom_settled(req);
                            }
                        });
                    }
                })
                .on_layout(move |b: &Bounds<Points>| {
                    let bw = b.size.width.0;
                    let bh = b.size.height.0;
                    if bw > 0.0 && bh > 0.0 {
                        let (prev_w, prev_h) = viewport_size.get_untracked();
                        if (bw - prev_w).abs() > 1.0 || (bh - prev_h).abs() > 1.0 {
                            viewport_size.set((bw, bh));
                        }
                        vh_on_layout.set(bh);
                        refresh_on_layout();
                        let dpr_now = (effective_preview_dpr() * 100.0).round() as u32;
                        if dpr_now != dpr_on_layout.get() {
                            dpr_on_layout.set(dpr_now);
                            if has_pages.get_untracked() {
                                let (lo, hi) = visible_window.get_untracked();
                                let z = zoom_f32.get_untracked();
                                on_zoom_settled(build_req_on_layout(lo, hi, z));
                            }
                        }
                    }
                })
                .on_wheel(move |e: &WheelEvent| {
                    let (_, dy) = e.delta.xy();
                    if e.modifiers.ctrl || e.modifiers.cmd {
                        let notches = wheel_delta_to_zoom_notches(e.delta);
                        if notches.abs() > 0.001 {
                            let hold_sy =
                                virtual_sy_on_wheel.get().unwrap_or_else(|| sy_on_wheel.get());
                            virtual_sy_on_wheel.set(Some(hold_sy));
                            // Cross-platform safety hold (Windows already consumes Ctrl+Wheel
                            // before wheel_input runs).
                            scroll_ref.scroll_to(point(px(0.0), px(hold_sy)), false);
                            fit_width_active.set(false);
                            let base_target = if active_on_wheel.get() {
                                target_on_wheel.get()
                            } else {
                                zoom_f32.get_untracked()
                            };
                            let next_target = (base_target + notches * 10.0).clamp(50.0, 300.0);
                            animate_on_wheel(next_target);
                            let target_u32 = next_target.round().clamp(50.0, 300.0) as u32;
                            if zoom_percent.get_untracked() != target_u32 {
                                zoom_percent.set(target_u32);
                            }
                        }
                    } else if dy.abs() > 0.0 {
                        if active_on_wheel.get() {
                            seq_on_wheel.set(seq_on_wheel.get().wrapping_add(1));
                            commit_on_wheel(target_on_wheel.get());
                        }
                        last_user_scroll_at.set(Some(std::time::Instant::now()));
                    }
                })
                .bg(move || {
                    let eff = effective_preview_theme(bg_theme.get(), preview_dark.get());
                    if eff == PreviewBackgroundTheme::Original {
                        theme().sidebar
                    } else {
                        rgb_to_hsla(eff.palette().canvas).into()
                    }
                })
                .child(
                    view()
                        .py(px(PREVIEW_OUTER_PAD_PX))
                        .pl(px(8.0))
                        .pr(px(22.0)) // Clear of the 16px scrollbar
                        .gap(px(PREVIEW_PAGE_GAP_PX))
                        .flex_col()
                        // Inline Setup Banner only when NEITHER in-process Typst NOR external `typst` is active
                        .child(when(
                            move || {
                                live_state.with(|s| {
                                    !s.in_process_active
                                        && s.detected_typst.is_none()
                                        && s.pages.is_empty()
                                        && !s.html_preview_mode
                                })
                            },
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
                                        text("Paste the full path to your installed typst and tinymist executables below so Ecclesia Editor can compile and run them in the background:")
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
                        // Live Typst HTML Preview Mode (HtmlDocument export preview)
                        .child(when(
                            move || live_state.with(|s| s.html_preview_mode),
                            move || {
                                view()
                                    .test_id("typst-html-preview-pane")
                                    .flex_col()
                                    .gap_2()
                                    .p_3()
                                    .rounded(px(8.0))
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .pb_2()
                                            .border_b_1()
                                            .border_color(move || theme().border)
                                            .child(pill_badge("HTML5 LIVE"))
                                            .child(
                                                text("Typst In-Process HTML Preview")
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(view().flex_1())
                                            .child(action_button(
                                                move || {
                                                    if live_state.with(|s| s.html_show_raw_source) {
                                                        "Rendered"
                                                    } else {
                                                        "Raw HTML"
                                                    }
                                                },
                                                ButtonVariant::Ghost,
                                                move || {
                                                    live_state.update(|s| {
                                                        s.html_show_raw_source =
                                                            !s.html_show_raw_source;
                                                    });
                                                },
                                            ))
                                            .child(action_button(
                                                "Copy HTML",
                                                ButtonVariant::Secondary,
                                                move || {
                                                    let raw = live_state
                                                        .with_untracked(|s| s.html_source.clone());
                                                    drop(set_clipboard_text(raw));
                                                },
                                            )),
                                    )
                                    .child(when(
                                        move || live_state.with(|s| !s.html_show_raw_source),
                                        move || {
                                            text_view()
                                                .markdown(move || {
                                                    Some(SharedString::from(live_state.with(|s| {
                                                        if s.html_preview_markdown.is_empty() {
                                                            "_Compiling Typst HTML preview..._"
                                                                .to_owned()
                                                        } else {
                                                            s.html_preview_markdown.clone()
                                                        }
                                                    })))
                                                })
                                                .options(MarkdownOptions::default())
                                                .selectable(true)
                                        },
                                    ))
                                    .child(when(
                                        move || live_state.with(|s| s.html_show_raw_source),
                                        move || {
                                            view()
                                                .p_2()
                                                .rounded(px(6.0))
                                                .bg(move || theme().sidebar)
                                                .child(
                                                    text(move || {
                                                        live_state.with(|s| {
                                                            if s.html_source.is_empty() {
                                                                "<!-- Compiling HTML... -->"
                                                                    .to_owned()
                                                            } else {
                                                                s.html_source.clone()
                                                            }
                                                        })
                                                    })
                                                    .text_xs()
                                                    .font_family(
                                                        ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK,
                                                    )
                                                    .text_color(move || theme().foreground),
                                                )
                                        },
                                    ))
                            },
                        ))
                        // Virtualized Continuous Stack of Direct-File Crisp Typst Pages
                        .child(when(
                            move || {
                                live_state.with(|s| !s.html_preview_mode && !s.pages.is_empty())
                            },
                            move || {
                                let cache_for_rows = rgba_src_cache.clone();
                                let band_cache_for_rows = band_src_cache.clone();
                                view()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(PREVIEW_PAGE_GAP_PX))
                                    .transform_origin(nsh_core::TransformOrigin {
                                        x: DefiniteLength::Fraction(Percentage(0.5)),
                                        y: DefiniteLength::Fraction(Percentage(0.0)),
                                        z: px(0.0),
                                    })
                                    .bind_translate_y(&gpu_zoom_ty)
                                    .bind_scale(&gpu_zoom_scale)
                                    .child(each(
                                        move || live_state.with(|s| s.pages.clone()),
                                        |p: &RenderedTypstPage| p.page_index,
                                        move |page_sig, _idx| {
                                            let p_idx = page_sig.get_untracked().page_index;
                                            let is_visible = move || {
                                                let (lo, hi) = visible_window.get();
                                                p_idx >= lo && p_idx <= hi
                                            };

                                            let page_w_fn = move || {
                                                let p = page_sig.get();
                                                let (w, _) = page_display_size_snapped(
                                                    &p,
                                                    zoom_f32.get(),
                                                    slide_mode.get(),
                                                    effective_preview_dpr(),
                                                );
                                                px(w)
                                            };
                                            let page_h_fn = move || {
                                                let p = page_sig.get();
                                                let (_, h) = page_display_size_snapped(
                                                    &p,
                                                    zoom_f32.get(),
                                                    slide_mode.get(),
                                                    effective_preview_dpr(),
                                                );
                                                px(h)
                                            };

                                            let local_to_page_pt = move |lx: f32, ly: f32| -> (f32, f32) {
                                                let p = page_sig.get_untracked();
                                                let (dw, dh) = page_display_size_snapped(
                                                    &p,
                                                    zoom_f32.get_untracked(),
                                                    slide_mode.get_untracked(),
                                                    effective_preview_dpr(),
                                                );
                                                let x_pt = (lx / dw.max(1.0)).clamp(0.0, 1.0)
                                                    * p.width_pt();
                                                let y_pt = (ly / dh.max(1.0)).clamp(0.0, 1.0)
                                                    * p.height_pt();
                                                (x_pt, y_pt)
                                            };

                                            view()
                                                .relative()
                                                .w(page_w_fn)
                                                .h(page_h_fn)
                                                .rounded(px(3.0))
                                                .overflow_hidden()
                                                .bg(move || {
                                                    let eff = effective_preview_theme(
                                                        bg_theme.get(),
                                                        preview_dark.get(),
                                                    );
                                                    rgb_to_hsla(eff.palette().paper)
                                                })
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
                                                    let (dw, dh) = page_display_size_snapped(
                                                        &p,
                                                        zoom_f32.get_untracked(),
                                                        slide_mode.get_untracked(),
                                                        effective_preview_dpr(),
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

                                                    // Single click: first check clickable internal/external links on this page!
                                                    if let Some(hit_link) = live_state
                                                        .with_untracked(|st| {
                                                            st.find_link_at(p_idx, x_pt, y_pt)
                                                        })
                                                    {
                                                        selection.update(|sel| {
                                                            sel.text.clear();
                                                            sel.rects.clear();
                                                        });
                                                        match hit_link.target {
                                                            PreviewLinkTarget::ExternalUrl(url) => {
                                                                on_open_external_url(url);
                                                            }
                                                            PreviewLinkTarget::InternalPage {
                                                                page_index: target_pg,
                                                                y_pt: target_y,
                                                                ..
                                                            } => {
                                                                let scroll_y = live_state
                                                                    .with_untracked(|st| {
                                                                        compute_page_scroll_y_f32(
                                                                            &st.pages,
                                                                            target_pg,
                                                                            target_y,
                                                                            zoom_f32
                                                                                .get_untracked(),
                                                                            slide_mode
                                                                                .get_untracked(),
                                                                        )
                                                                    });
                                                                scroll_ref.scroll_to(
                                                                    point(px(0.0), px(scroll_y)),
                                                                    smooth_scrolling
                                                                        .get_untracked(),
                                                                );
                                                                current_page.set(target_pg);
                                                                let next_seq = jump_flash
                                                                    .get_untracked()
                                                                    .map_or(1, |f| {
                                                                        f.seq.saturating_add(1)
                                                                    });
                                                                jump_flash.set(Some(
                                                                    PreviewJumpFlash {
                                                                        page_index: target_pg,
                                                                        y_pt: target_y,
                                                                        seq: next_seq,
                                                                    },
                                                                ));
                                                            }
                                                        }
                                                        return;
                                                    }

                                                    // Single click -> clear text selection & fire exact SyncTeX!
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
                                                // 1. Virtualized Zero-PNG In-Memory RGBA Page Image
                                                //    (`ImageSrc::rgba` direct to GPU, with legacy PNG fallback)
                                                .child(when(
                                                    move || {
                                                        is_visible()
                                                            && page_sig.with(|p| p.is_rendered())
                                                    },
                                                    {
                                                        let page_rgba_cache =
                                                            cache_for_rows.clone();
                                                        move || {
                                                            let img_cache = page_rgba_cache.clone();
                                                            image(move || {
                                                                let _rev = themed_sidecar_rev.get();
                                                                let p = page_sig.get();
                                                                resolve_themed_page_image_src(
                                                                    &p,
                                                                    bg_theme.get(),
                                                                    preview_dark.get(),
                                                                    preserve_images_in_dark.get(),
                                                                    &img_cache,
                                                                )
                                                            })
                                                            .w(page_w_fn)
                                                            .h(page_h_fn)
                                                            .object_fit(ResizeMode::Stretch)
                                                            .style_when(
                                                                move || {
                                                                    let _rev =
                                                                        themed_sidecar_rev.get();
                                                                    page_sig.with(|p| {
                                                                        themed_page_needs_css_dark_invert(
                                                                            p,
                                                                            bg_theme.get(),
                                                                            preview_dark.get(),
                                                                            preserve_images_in_dark
                                                                                .get(),
                                                                        )
                                                                    })
                                                                },
                                                                |s| {
                                                                    s.invert(0.89)
                                                                        .hue_rotate(deg(180.0))
                                                                },
                                                            )
                                                        }
                                                    },
                                                ))
                                                // 1z. Exact-1:1 Physical-Pixel HiDPI Viewport Band Overlay
                                                //     Renders ONLY the visible vertical slice at up to 432 PPI
                                                //     directly on top of the compact base page for native-PDF
                                                //     sharpness with minimal RAM & CPU overhead.
                                                .child(when(
                                                    move || {
                                                        is_visible()
                                                            && page_sig.with(|p| {
                                                                p.crisp_band.as_ref().is_some_and(
                                                                    |b| b.render_rev == p.render_rev,
                                                                )
                                                            })
                                                    },
                                                    {
                                                        let page_band_cache =
                                                            band_cache_for_rows.clone();
                                                        move || {
                                                            let img_cache = page_band_cache.clone();
                                                            image(move || {
                                                                let _rev = themed_sidecar_rev.get();
                                                                let p = page_sig.get();
                                                                if let Some(band) =
                                                                    p.crisp_band.as_ref()
                                                                {
                                                                    resolve_themed_band_image_src(
                                                                        band,
                                                                        bg_theme.get(),
                                                                        preview_dark.get(),
                                                                        preserve_images_in_dark
                                                                            .get(),
                                                                        &img_cache,
                                                                    )
                                                                } else {
                                                                    ImageSrc::from("")
                                                                }
                                                            })
                                                            .absolute()
                                                            .left_0()
                                                            .top(move || {
                                                                let p = page_sig.get();
                                                                let dpr = effective_preview_dpr();
                                                                let (_, dh) =
                                                                    page_display_size_snapped(
                                                                        &p,
                                                                        zoom_f32.get(),
                                                                        slide_mode.get(),
                                                                        dpr,
                                                                    );
                                                                let y0 = p
                                                                    .crisp_band
                                                                    .as_ref()
                                                                    .map_or(0.0, RenderedPageBand::y0_pt);
                                                                px(snap_to_physical_px(
                                                                    (y0 / p.height_pt().max(1.0))
                                                                        * dh,
                                                                    dpr,
                                                                ))
                                                            })
                                                            .w(page_w_fn)
                                                            .h(move || {
                                                                let p = page_sig.get();
                                                                let dpr = effective_preview_dpr();
                                                                let (_, dh) =
                                                                    page_display_size_snapped(
                                                                        &p,
                                                                        zoom_f32.get(),
                                                                        slide_mode.get(),
                                                                        dpr,
                                                                    );
                                                                let (y0, y1) = p
                                                                    .crisp_band
                                                                    .as_ref()
                                                                    .map_or((0.0, 0.0), |b| {
                                                                        (b.y0_pt(), b.y1_pt())
                                                                    });
                                                                let h_pt = p.height_pt().max(1.0);
                                                                let top_dip = snap_to_physical_px(
                                                                    (y0 / h_pt) * dh,
                                                                    dpr,
                                                                );
                                                                let bot_dip = snap_to_physical_px(
                                                                    (y1 / h_pt) * dh,
                                                                    dpr,
                                                                );
                                                                px((bot_dip - top_dip)
                                                                    .max(1.0 / dpr))
                                                            })
                                                            .object_fit(ResizeMode::Stretch)
                                                            .pointer_events(PointerEvents::None)
                                                            .style_when(
                                                                move || {
                                                                    let _rev =
                                                                        themed_sidecar_rev.get();
                                                                    page_sig.with(|p| {
                                                                        p.crisp_band
                                                                            .as_ref()
                                                                            .is_some_and(|b| {
                                                                                themed_band_needs_css_dark_invert(
                                                                                    b,
                                                                                    bg_theme.get(),
                                                                                    preview_dark.get(),
                                                                                    preserve_images_in_dark
                                                                                        .get(),
                                                                                )
                                                                            })
                                                                    })
                                                                },
                                                                |s| {
                                                                    s.invert(0.89)
                                                                        .hue_rotate(deg(180.0))
                                                                },
                                                            )
                                                        }
                                                    },
                                                ))
                                                // 1a. Brief placeholder while lazy off-screen page rasterizes (~15ms)
                                                .child(when(
                                                    move || {
                                                        is_visible()
                                                            && page_sig.with(|p| !p.is_rendered())
                                                    },
                                                    move || {
                                                        view()
                                                            .flex_1()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                text(format!(
                                                                    "Rendering page {}...",
                                                                    p_idx + 1
                                                                ))
                                                                .text_xs()
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                            )
                                                    },
                                                ))
                                                // 1b. Clickable Link Hotspot Subtle Indicators (`#link(...)`, TOC, `#ref`)
                                                .child(when(
                                                    move || {
                                                        is_visible()
                                                            && live_state.with(|s| {
                                                                s.links.iter().any(|l| {
                                                                    l.page_index == p_idx
                                                                })
                                                            })
                                                    },
                                                    move || {
                                                        view()
                                                            .absolute()
                                                            .inset_0()
                                                            .pointer_events(PointerEvents::None)
                                                            .child(each(
                                                                move || {
                                                                    live_state.with(|s| {
                                                                        s.links
                                                                            .iter()
                                                                            .enumerate()
                                                                            .filter(|(_, l)| {
                                                                                l.page_index
                                                                                    == p_idx
                                                                            })
                                                                            .map(|(i, l)| {
                                                                                (i, l.clone())
                                                                            })
                                                                            .collect::<Vec<_>>()
                                                                    })
                                                                },
                                                                move |(i, l)| {
                                                                    format!(
                                                                        "link-{p_idx}-{i}-{:.1}-{:.1}",
                                                                        l.x_pt, l.y_pt
                                                                    )
                                                                },
                                                                move |item_sig, _| {
                                                                    view()
                                                                        .test_id(
                                                                            "preview-link-hotspot",
                                                                        )
                                                                        .absolute()
                                                                        .left(move || {
                                                                            let (_, l) =
                                                                                item_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (dw, _) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px(l.x_pt
                                                                                / p.width_pt()
                                                                                    .max(1.0)
                                                                                * dw)
                                                                        })
                                                                        .top(move || {
                                                                            let (_, l) =
                                                                                item_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (_, dh) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px(l.y_pt
                                                                                / p.height_pt()
                                                                                    .max(1.0)
                                                                                * dh)
                                                                        })
                                                                        .w(move || {
                                                                            let (_, l) =
                                                                                item_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (dw, _) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px((l.w_pt
                                                                                / p.width_pt()
                                                                                    .max(1.0)
                                                                                * dw)
                                                                            .max(4.0))
                                                                        })
                                                                        .h(move || {
                                                                            let (_, l) =
                                                                                item_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (_, dh) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode
                                                                                        .get(),
                                                                                );
                                                                            px((l.h_pt
                                                                                / p.height_pt()
                                                                                    .max(1.0)
                                                                                * dh)
                                                                            .max(6.0))
                                                                        })
                                                                        .rounded(px(2.0))
                                                                        .border_b_1()
                                                                        .border_color(hsla(
                                                                            214.0 / 360.0,
                                                                            0.85,
                                                                            0.55,
                                                                            0.38,
                                                                        ))
                                                                        .bg(hsla(
                                                                            214.0 / 360.0,
                                                                            0.85,
                                                                            0.55,
                                                                            0.06,
                                                                        ))
                                                                },
                                                            ))
                                                    },
                                                ))
                                                // 2. Visual SyncTeX Jump Flash Cobalt Highlight Band
                                                .child(when(
                                                    move || {
                                                        jump_flash.get().is_some_and(|f| {
                                                            f.page_index == p_idx
                                                        })
                                                    },
                                                    move || {
                                                        view()
                                                            .test_id(
                                                                format!(
                                                                    "preview-jump-flash-{}",
                                                                    p_idx + 1
                                                                )
                                                                .as_str(),
                                                            )
                                                            .absolute()
                                                            .left_0()
                                                            .right_0()
                                                            .top(move || {
                                                                let y_pt = jump_flash
                                                                    .get()
                                                                    .map_or(0.0, |f| f.y_pt);
                                                                let p = page_sig.get();
                                                                let (_, dh) =
                                                                    page_display_size_f32(
                                                                        &p,
                                                                        zoom_f32.get(),
                                                                        slide_mode.get(),
                                                                    );
                                                                let top_px = (y_pt
                                                                    / p.height_pt().max(1.0)
                                                                    * dh
                                                                    - 10.0)
                                                                    .clamp(0.0, (dh - 26.0).max(0.0));
                                                                px(top_px)
                                                            })
                                                            .h(px(26.0))
                                                            .pointer_events(PointerEvents::None)
                                                            .bg(hsla(
                                                                217.0 / 360.0,
                                                                0.91,
                                                                0.60,
                                                                0.28,
                                                            ))
                                                            .border_t_1()
                                                            .border_b_1()
                                                            .border_color(hsla(
                                                                217.0 / 360.0,
                                                                0.91,
                                                                0.58,
                                                                0.55,
                                                            ))
                                                            // Crisp left cobalt accent bar
                                                            .child(
                                                                view()
                                                                    .absolute()
                                                                    .left_0()
                                                                    .top_0()
                                                                    .bottom_0()
                                                                    .w(px(3.0))
                                                                    .bg(hsla(
                                                                        217.0 / 360.0,
                                                                        0.91,
                                                                        0.56,
                                                                        0.96,
                                                                    )),
                                                            )
                                                    },
                                                ))
                                                // 3. In-Preview Search Match Highlight Rectangles (Amber / Active Orange)
                                                .child(when(
                                                    move || {
                                                        search.with(|s| {
                                                            s.open
                                                                && s.matches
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
                                                                    search.with(|s| {
                                                                        s.matches
                                                                            .iter()
                                                                            .enumerate()
                                                                            .filter(|(_, r)| {
                                                                                r.page_index
                                                                                    == p_idx
                                                                            })
                                                                            .map(|(global_i, r)| {
                                                                                (
                                                                                    global_i,
                                                                                    *r,
                                                                                    global_i
                                                                                        == s.active_idx,
                                                                                )
                                                                            })
                                                                            .collect::<Vec<_>>()
                                                                    })
                                                                },
                                                                |(global_i, _, _)| *global_i,
                                                                move |hit_sig, _| {
                                                                    view()
                                                                        .absolute()
                                                                        .left(move || {
                                                                            let (_, r, _) =
                                                                                hit_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (dw, _) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
                                                                                );
                                                                            px(r.x_pt
                                                                                / p.width_pt()
                                                                                    .max(1.0)
                                                                                * dw)
                                                                        })
                                                                        .top(move || {
                                                                            let (_, r, _) =
                                                                                hit_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (_, dh) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
                                                                                );
                                                                            px(r.y_pt
                                                                                / p.height_pt()
                                                                                    .max(1.0)
                                                                                * dh)
                                                                        })
                                                                        .w(move || {
                                                                            let (_, r, _) =
                                                                                hit_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (dw, _) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
                                                                                );
                                                                            px((r.width_pt
                                                                                / p.width_pt()
                                                                                    .max(1.0)
                                                                                * dw)
                                                                                .max(4.0))
                                                                        })
                                                                        .h(move || {
                                                                            let (_, r, _) =
                                                                                hit_sig.get();
                                                                            let p = page_sig.get();
                                                                            let (_, dh) =
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
                                                                                );
                                                                            px((r.height_pt
                                                                                / p.height_pt()
                                                                                    .max(1.0)
                                                                                * dh)
                                                                                .max(8.0))
                                                                        })
                                                                        .rounded(px(2.0))
                                                                        .bg(move || {
                                                                            let (_, _, is_active) =
                                                                                hit_sig.get();
                                                                            if is_active {
                                                                                hsla(
                                                                                    24.0 / 360.0,
                                                                                    0.96,
                                                                                    0.54,
                                                                                    0.56,
                                                                                )
                                                                            } else {
                                                                                hsla(
                                                                                    38.0 / 360.0,
                                                                                    0.96,
                                                                                    0.52,
                                                                                    0.34,
                                                                                )
                                                                            }
                                                                        })
                                                                        .border_1()
                                                                        .border_color(move || {
                                                                            let (_, _, is_active) =
                                                                                hit_sig.get();
                                                                            if is_active {
                                                                                hsla(
                                                                                    24.0 / 360.0,
                                                                                    0.95,
                                                                                    0.48,
                                                                                    0.92,
                                                                                )
                                                                            } else {
                                                                                hsla(
                                                                                    38.0 / 360.0,
                                                                                    0.90,
                                                                                    0.46,
                                                                                    0.45,
                                                                                )
                                                                            }
                                                                        })
                                                                },
                                                            ))
                                                    },
                                                ))
                                                // 4. Native Text Selection Highlight Rectangles Overlay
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
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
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
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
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
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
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
                                                                                page_display_size_f32(
                                                                                    &p,
                                                                                    zoom_f32.get(),
                                                                                    slide_mode.get(),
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
                                                // 5. Bottom-Right Overlaid Page Badge (11)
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
                                                        .border_curve(BorderCurve::Continuous)
                                                        .bg(move || {
                                                            let eff = effective_preview_theme(
                                                                bg_theme.get(),
                                                                preview_dark.get(),
                                                            );
                                                            rgb_to_hsla(eff.palette().paper)
                                                                .opacity(0.92)
                                                        })
                                                        .border_1()
                                                        .border_color(move || {
                                                            let eff = effective_preview_theme(
                                                                bg_theme.get(),
                                                                preview_dark.get(),
                                                            );
                                                            rgb_to_hsla(eff.palette().ink)
                                                                .opacity(0.24)
                                                        })
                                                        .child(
                                                            text(move || {
                                                                let total = total_pages.get();
                                                                format!(
                                                                    "Page {} / {total}",
                                                                    p_idx + 1
                                                                )
                                                            })
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                let eff = effective_preview_theme(
                                                                    bg_theme.get(),
                                                                    preview_dark.get(),
                                                                );
                                                                AdaptiveColor::from(rgb_to_hsla(
                                                                    eff.palette().ink,
                                                                ))
                                                            }),
                                                        ),
                                                )
                                                // 6. Non-Layout-Shrinking Border Overlay so the page
                                                //    bitmap keeps exact 1:1 physical pixels without a
                                                //    2-DIP border-box squeeze!
                                                .child(
                                                    view()
                                                        .absolute()
                                                        .inset_0()
                                                        .rounded(px(3.0))
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .pointer_events(PointerEvents::None),
                                                )
                                        },
                                    ))
                            },
                        )),
                ),
        )
}

/// Renders a complete standalone Pop-Out Preview window body with its own toolbar (Dark Mode,
/// Image-Preserving Dark toggle, Zoom, Fit Width, Fit Page, Search, Present, Refresh) and a
/// full virtualized smooth-scrolling page viewport synced live to the same [`TypstLiveState`]
/// and bidirectional SyncTeX signals.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_popout_window_view(
    sigs: TypstPreviewSignals,
    on_toggle_dark: impl Fn() + Copy + 'static,
    on_fit_width: impl Fn() + Copy + 'static,
    on_fit_page: impl Fn() + Copy + 'static,
    on_start_present: impl Fn() + Copy + 'static,
    on_recompile: impl Fn() + Copy + 'static,
    on_click_sync: impl Fn(usize, f32, f32) + Copy + 'static,
    on_request_text_layers: impl Fn() + Copy + 'static,
    on_save_paths: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let popout_scroll_ref = element_ref();
    let popout_viewport = signal((720.0_f32, 860.0_f32));
    let popout_sigs = TypstPreviewSignals {
        scroll_ref: popout_scroll_ref,
        viewport_size: popout_viewport,
        ..sigs
    };

    let live_state = popout_sigs.live_state;
    let zoom_percent = popout_sigs.zoom_percent;
    let zoom_f32 = popout_sigs.zoom_f32;
    let fit_width_active = popout_sigs.fit_width_active;
    let preview_dark = popout_sigs.preview_dark;
    let bg_theme = popout_sigs.bg_theme;
    let bg_picker_open = popout_sigs.bg_picker_open;
    let preserve_images_in_dark = popout_sigs.preserve_images_in_dark;
    let slide_mode = popout_sigs.slide_mode;
    let icon_size_px = popout_sigs.icon_size_px;
    let search = popout_sigs.search;
    let current_page = popout_sigs.current_page;
    let jump_flash = popout_sigs.jump_flash;
    let smooth_scrolling = popout_sigs.smooth_scrolling;
    let toolbar_icon_px = move || f32::from(icon_size_px.get()).clamp(14.0, 32.0);

    // Mirror SyncTeX jump events into this detached window's own scroll container.
    effect(move || {
        if let Some(flash) = jump_flash.get() {
            let y = live_state.with_untracked(|st| {
                compute_page_scroll_y_f32(
                    &st.pages,
                    flash.page_index,
                    flash.y_pt,
                    zoom_f32.get_untracked(),
                    slide_mode.get_untracked(),
                )
            });
            popout_scroll_ref.scroll_to(point(px(0.0), px(y)), smooth_scrolling.get_untracked());
        }
    });

    view()
        .test_id("typst-popout-window")
        .flex_1()
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        // Detached Window Top Toolbar
        .child(
            view()
                .h(move || px((toolbar_icon_px() + 16.0).clamp(36.0, 50.0)))
                .px(px(10.0))
                .flex_row()
                .items_center()
                .gap_2()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view(Icon::BookOpen, 15.0))
                .child(
                    text("Typst Live Preview")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(pill_badge(move || {
                    live_state.with(|s| {
                        let total = s.pages.len();
                        if total == 0 {
                            "No pages".to_owned()
                        } else {
                            let cur = (current_page.get() + 1).min(total);
                            format!("Pg {cur} / {total} | {}ms", s.compile_time_ms)
                        }
                    })
                }))
                .child(view().flex_1())
                .child(compact_toolbar_icon_button(
                    Icon::Palette,
                    toolbar_icon_px,
                    "Change Typst Preview Background Theme",
                    move || {
                        bg_picker_open.get() || bg_theme.get() != PreviewBackgroundTheme::Original
                    },
                    move || bg_picker_open.update(|open| *open = !*open),
                ))
                .child(when(
                    move || !preview_dark.get(),
                    move || {
                        compact_toolbar_icon_button(
                            Icon::Moon,
                            toolbar_icon_px,
                            "Switch Preview to Dark Mode",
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
                            "Switch Preview to Light Mode",
                            move || true,
                            on_toggle_dark,
                        )
                    },
                ))
                .child(when(
                    move || preview_dark.get(),
                    move || {
                        button()
                            .accessibility_label("Toggle Image-Preserving Smart Dark Mode")
                            .tooltip(bar_tooltip("Toggle Image-Preserving Smart Dark Mode"))
                            .selected(move || preserve_images_in_dark.get())
                            .on_press(move || preserve_images_in_dark.update(|v| *v = !*v))
                            .cursor(Cursor::Pointer)
                            .h(px(28.0))
                            .px(px(8.0))
                            .items_center()
                            .justify_center()
                            .rounded(move || theme().radius * 0.55)
                            .border_curve(BorderCurve::Continuous)
                            .border_1()
                            .border_color(move || {
                                if preserve_images_in_dark.get() {
                                    theme().primary
                                } else {
                                    theme().border
                                }
                            })
                            .bg(move || {
                                if preserve_images_in_dark.get() {
                                    theme().secondary
                                } else {
                                    theme().background
                                }
                            })
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text(move || {
                                    if preserve_images_in_dark.get() {
                                        "Img: Keep"
                                    } else {
                                        "Img: Invert"
                                    }
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                            )
                    },
                ))
                .child(compact_toolbar_icon_button(
                    Icon::ZoomOut,
                    toolbar_icon_px,
                    "Zoom Out Preview",
                    move || false,
                    move || {
                        fit_width_active.set(false);
                        zoom_percent.update(|z| *z = z.saturating_sub(15).max(50));
                    },
                ))
                .child(
                    button()
                        .accessibility_label("Reset Zoom to 100%")
                        .tooltip(bar_tooltip("Reset Zoom to 100%"))
                        .on_press(move || {
                            fit_width_active.set(false);
                            zoom_percent.set(100);
                        })
                        .cursor(Cursor::Pointer)
                        .h(px(30.0))
                        .px(px(6.0))
                        .rounded(move || theme().radius * 0.55)
                        .border_curve(BorderCurve::Continuous)
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            text(move || format!("{}%", zoom_f32.get().round() as u32))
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
                    move || {
                        fit_width_active.set(false);
                        zoom_percent.update(|z| *z = (*z + 15).min(300));
                    },
                ))
                .child(compact_toolbar_icon_button(
                    Icon::Maximize,
                    toolbar_icon_px,
                    "Fit Preview to Width",
                    move || fit_width_active.get(),
                    move || {
                        fit_width_active.set(true);
                        let (vw, _) = popout_viewport.get_untracked();
                        let fit = live_state.with_untracked(|s| {
                            s.pages
                                .first()
                                .map(|p| compute_fit_width_zoom(p, vw, slide_mode.get_untracked()))
                        });
                        if let Some(pct) = fit {
                            zoom_percent.set(pct.round().clamp(50.0, 300.0) as u32);
                        } else {
                            on_fit_width();
                        }
                    },
                ))
                .child(compact_toolbar_icon_button(
                    Icon::FileText,
                    toolbar_icon_px,
                    "Fit Whole Page in Window",
                    move || false,
                    move || {
                        fit_width_active.set(false);
                        let (vw, vh) = popout_viewport.get_untracked();
                        let fit = live_state.with_untracked(|s| {
                            s.pages.first().map(|p| {
                                compute_fit_page_zoom(p, vw, vh, slide_mode.get_untracked())
                            })
                        });
                        if let Some(pct) = fit {
                            zoom_percent.set(pct.round().clamp(50.0, 300.0) as u32);
                        } else {
                            on_fit_page();
                        }
                    },
                ))
                .child(compact_toolbar_icon_button(
                    Icon::Search,
                    toolbar_icon_px,
                    "Search Text in Preview",
                    move || search.with(|s| s.open),
                    move || {
                        search.update(|s| {
                            s.open = !s.open;
                            if !s.open {
                                s.matches.clear();
                            }
                        });
                    },
                ))
                .child(compact_toolbar_icon_button(
                    Icon::Presentation,
                    toolbar_icon_px,
                    "Start Slide Presentation",
                    move || false,
                    on_start_present,
                ))
                .child(compact_toolbar_icon_button(
                    Icon::RefreshCw,
                    toolbar_icon_px,
                    "Recompile Typst Preview",
                    move || false,
                    on_recompile,
                )),
        )
        // Full Virtualized Smooth-Scrolling Document Viewport
        .child(render_preview_viewport_core(
            popout_sigs,
            on_click_sync,
            |_| {},
            |_| {},
            on_request_text_layers,
            on_save_paths,
            on_open_settings,
        ))
}

/// Renders the full-screen dark presentation stage overlay displaying `pages[current_slide]`
/// fitted crisply with interactive freehand pen/highlighter ink drawing, keyboard shortcuts
/// (`Left`/`Right`/`Space`/`C`/`Esc`), and a floating bottom presenter bar.
#[allow(clippy::too_many_lines)]
pub(crate) fn typst_presentation_overlay(
    live_state: Signal<TypstLiveState>,
    presentation: Signal<PresentationState>,
    preview_dark: Signal<bool>,
    preserve_images_in_dark: Signal<bool>,
    on_open_speaker: impl Fn() + Copy + 'static,
    on_exit: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let stage_size = signal((1280.0_f32, 760.0_f32));

    let go_next = move || {
        let count = live_state.with_untracked(|s| s.pages.len());
        presentation.update(|p| p.next_slide(count));
    };
    let go_prev = move || {
        presentation.update(PresentationState::prev_slide);
    };

    // Global presentation navigation & exit shortcuts while the overlay is mounted.
    let key_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: false,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    for key_name in ["right", "down", "space", "pagedown"] {
        on_key_with(key_name, key_opts, move |_| {
            if presentation.with_untracked(|p| p.open) {
                go_next();
            }
        });
    }
    for key_name in ["left", "up", "pageup"] {
        on_key_with(key_name, key_opts, move |_| {
            if presentation.with_untracked(|p| p.open) {
                go_prev();
            }
        });
    }
    on_key_with("c", key_opts, move |_| {
        if presentation.with_untracked(|p| p.open) {
            presentation.update(PresentationState::clear_ink);
        }
    });
    on_key_with("escape", key_opts, move |_| {
        if presentation.with_untracked(|p| p.open) {
            on_exit();
        }
    });

    let current_page_opt = move || {
        let idx = presentation.with(|p| p.current_slide);
        live_state.with(|s| {
            if s.pages.is_empty() {
                None
            } else {
                s.pages.get(idx.min(s.pages.len() - 1)).cloned()
            }
        })
    };

    let slide_dims = move || -> (f32, f32) {
        let (sw, sh) = stage_size.get();
        if let Some(page) = current_page_opt() {
            fit_slide_in_stage(&page, sw, (sh - 76.0).max(200.0), 28.0)
        } else {
            (640.0, 360.0)
        }
    };

    view()
        .test_id("typst-presentation-overlay")
        .absolute()
        .inset_0()
        .flex_col()
        .items_center()
        .justify_center()
        .bg(hsla(224.0 / 360.0, 0.25, 0.05, 0.98))
        .on_layout(move |b: &Bounds<Points>| {
            let bw = b.size.width.0;
            let bh = b.size.height.0;
            if bw > 0.0 && bh > 0.0 {
                let (pw, ph) = stage_size.get_untracked();
                if (bw - pw).abs() > 2.0 || (bh - ph).abs() > 2.0 {
                    stage_size.set((bw, bh));
                }
            }
        })
        // Centered Aspect-Fitted Slide Stage with Live Freehand Pen / Highlighter Drawing
        .child(
            view()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .pb(px(54.0))
                .child(when(
                    move || live_state.with(|s| s.pages.is_empty()),
                    move || {
                        text("Compile a Typst document to present slides.")
                            .text_sm()
                            .text_color(hsla(0.0, 0.0, 0.72, 1.0))
                    },
                ))
                .child(when(
                    move || live_state.with(|s| !s.pages.is_empty()),
                    move || {
                        view()
                            .test_id("typst-presentation-slide-stage")
                            .relative()
                            .w(move || px(slide_dims().0))
                            .h(move || px(slide_dims().1))
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .bg(move || {
                                if preview_dark.get() {
                                    hsla(228.0 / 360.0, 0.185, 0.106, 1.0)
                                } else {
                                    white()
                                }
                            })
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                            // Interactive freehand highlighter/pen drawing over the active slide
                            .claim_touches(TouchClaim::on_start())
                            .on_responder_grant(move |e: &ResponderEvent| {
                                let (sw, sh) = slide_dims();
                                let nx = (e.location.x.0 / sw.max(1.0)).clamp(0.0, 1.0);
                                let ny = (e.location.y.0 / sh.max(1.0)).clamp(0.0, 1.0);
                                presentation.update(|p| {
                                    p.active_stroke.clear();
                                    p.active_stroke.push((nx, ny));
                                });
                            })
                            .on_responder_move(move |e: &ResponderEvent| {
                                let (sw, sh) = slide_dims();
                                let nx = (e.location.x.0 / sw.max(1.0)).clamp(0.0, 1.0);
                                let ny = (e.location.y.0 / sh.max(1.0)).clamp(0.0, 1.0);
                                presentation.update(|p| {
                                    let push_it = p.active_stroke.last().is_none_or(|&(lx, ly)| {
                                        let dx = nx - lx;
                                        let dy = ny - ly;
                                        dx * dx + dy * dy >= 0.000_016
                                    });
                                    if push_it {
                                        p.active_stroke.push((nx, ny));
                                    }
                                });
                            })
                            .on_responder_release(move |_: &ResponderEvent| {
                                presentation.update(|p| {
                                    if !p.active_stroke.is_empty() {
                                        let finished = std::mem::take(&mut p.active_stroke);
                                        p.strokes.push(finished);
                                    }
                                });
                            })
                            // Rendered Slide Image (zero-PNG in-memory RGBA or legacy fallback)
                            .child({
                                let pres_cache = RgbaImageSrcCache::default();
                                image(move || {
                                    current_page_opt().map_or_else(
                                        || ImageSrc::from(""),
                                        |p| {
                                            let is_dark = preview_dark.get();
                                            let theme = if is_dark {
                                                PreviewBackgroundTheme::Dark
                                            } else {
                                                PreviewBackgroundTheme::Original
                                            };
                                            resolve_themed_page_image_src(
                                                &p,
                                                theme,
                                                is_dark,
                                                preserve_images_in_dark.get(),
                                                &pres_cache,
                                            )
                                        },
                                    )
                                })
                                .w(move || px(slide_dims().0))
                                .h(move || px(slide_dims().1))
                                .object_fit(ResizeMode::Contain)
                                .style_when(
                                    move || {
                                        current_page_opt().is_some_and(|p| {
                                            page_needs_css_dark_invert(
                                                &p,
                                                preview_dark.get(),
                                                preserve_images_in_dark.get(),
                                            )
                                        })
                                    },
                                    |s| s.invert(0.89).hue_rotate(deg(180.0)),
                                )
                            })
                            // Live Freehand Ink / Highlighter Overlay
                            .child(
                                view()
                                    .absolute()
                                    .inset_0()
                                    .pointer_events(PointerEvents::None)
                                    .child(each(
                                        move || {
                                            presentation.with(|p| {
                                                flatten_ink_points(&p.strokes, &p.active_stroke)
                                            })
                                        },
                                        |(id, _, _)| *id,
                                        move |dot_sig, _| {
                                            view()
                                                .absolute()
                                                .left(move || {
                                                    let (_, nx, _) = dot_sig.get();
                                                    px(nx * slide_dims().0 - 4.0)
                                                })
                                                .top(move || {
                                                    let (_, _, ny) = dot_sig.get();
                                                    px(ny * slide_dims().1 - 4.0)
                                                })
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .rounded(px(999.0))
                                                .bg(hsla(48.0 / 360.0, 0.98, 0.56, 0.72))
                                        },
                                    )),
                            )
                    },
                )),
        )
        // Floating Bottom Presenter Control Bar
        .child(
            view()
                .test_id("typst-presentation-controls")
                .absolute()
                .bottom(px(16.0))
                .px(px(12.0))
                .py(px(8.0))
                .flex_row()
                .items_center()
                .gap_2()
                .rounded(px(999.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(action_button("Prev", ButtonVariant::Secondary, go_prev))
                .child(pill_badge(move || {
                    let total = live_state.with(|s| s.pages.len());
                    if total == 0 {
                        "Slide 0 / 0".to_owned()
                    } else {
                        let cur = presentation.with(|p| p.current_slide).min(total - 1) + 1;
                        format!("Slide {cur} / {total}")
                    }
                }))
                .child(action_button("Next", ButtonVariant::Secondary, go_next))
                .child(
                    view()
                        .w(px(1.0))
                        .h(px(16.0))
                        .mx(px(2.0))
                        .bg(move || theme().border),
                )
                .child(action_button(
                    "Clear Ink",
                    ButtonVariant::Ghost,
                    move || {
                        presentation.update(PresentationState::clear_ink);
                    },
                ))
                .child(action_button(
                    "Speaker View",
                    ButtonVariant::Secondary,
                    on_open_speaker,
                ))
                .child(close_action_button(
                    "Exit (Esc)",
                    "Exit Slide Presentation (Esc)",
                    on_exit,
                )),
        )
}

/// Renders the detached dual-pane Speaker Console window with large **Current Slide** (mirrored
/// with live presenter ink strokes), side **Next Slide Preview**, live ticking `MM:SS`
/// **Elapsed Timer**, and **Prev / Next / Reset Timer / Clear Ink** buttons.
#[allow(clippy::too_many_lines)]
pub(crate) fn typst_speaker_window_view(
    live_state: Signal<TypstLiveState>,
    presentation: Signal<PresentationState>,
    preview_dark: Signal<bool>,
    preserve_images_in_dark: Signal<bool>,
    on_close_speaker: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let now_secs = signal(current_unix_secs());
    let current_pane_size = signal((720.0_f32, 520.0_f32));
    let next_pane_size = signal((300.0_f32, 220.0_f32));

    // Clean 1 Hz wall-clock ticker for the speaker elapsed timer; automatically terminates when
    // the speaker window closes.
    spawn(async move {
        loop {
            timer(Duration::from_secs(1)).await;
            if !presentation.with_untracked(|p| p.speaker_open) {
                break;
            }
            now_secs.set(current_unix_secs());
        }
    });

    let go_next = move || {
        let count = live_state.with_untracked(|s| s.pages.len());
        presentation.update(|p| p.next_slide(count));
    };
    let go_prev = move || {
        presentation.update(PresentationState::prev_slide);
    };

    let current_page_opt = move || {
        let idx = presentation.with(|p| p.current_slide);
        live_state.with(|s| {
            if s.pages.is_empty() {
                None
            } else {
                s.pages.get(idx.min(s.pages.len() - 1)).cloned()
            }
        })
    };

    let next_page_opt = move || {
        let idx = presentation.with(|p| p.current_slide);
        live_state.with(|s| s.pages.get(idx + 1).cloned())
    };

    let cur_slide_dims = move || -> (f32, f32) {
        let (pw, ph) = current_pane_size.get();
        if let Some(page) = current_page_opt() {
            fit_slide_in_stage(&page, pw, ph, 16.0)
        } else {
            (480.0, 270.0)
        }
    };

    let next_slide_dims = move || -> (f32, f32) {
        let (pw, ph) = next_pane_size.get();
        if let Some(page) = next_page_opt() {
            fit_slide_in_stage(&page, pw, ph, 10.0)
        } else {
            (240.0, 140.0)
        }
    };

    view()
        .test_id("typst-speaker-window")
        .flex_1()
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        // Top Speaker Control & Elapsed Timer Bar
        .child(
            view()
                .px(px(14.0))
                .py(px(10.0))
                .flex_row()
                .items_center()
                .gap_2()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view(Icon::Presentation, 16.0))
                .child(
                    text("Speaker Console")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(pill_badge(move || {
                    let total = live_state.with(|s| s.pages.len());
                    if total == 0 {
                        "Slide 0 / 0".to_owned()
                    } else {
                        let cur = presentation.with(|p| p.current_slide).min(total - 1) + 1;
                        format!("Slide {cur} / {total}")
                    }
                }))
                .child(view().flex_1())
                // Elapsed Timer Readout (`MM:SS`)
                .child(
                    view()
                        .test_id("typst-speaker-timer")
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            text(move || presentation.with(|p| p.elapsed_mm_ss(now_secs.get())))
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(action_button("Prev", ButtonVariant::Secondary, go_prev))
                .child(action_button("Next", ButtonVariant::Primary, go_next))
                .child(action_button(
                    "Reset Timer",
                    ButtonVariant::Secondary,
                    move || {
                        presentation.update(PresentationState::reset_timer);
                        now_secs.set(current_unix_secs());
                    },
                ))
                .child(action_button(
                    "Clear Ink",
                    ButtonVariant::Ghost,
                    move || {
                        presentation.update(PresentationState::clear_ink);
                    },
                ))
                .child(close_action_button(
                    "Close",
                    "Close Speaker Console",
                    on_close_speaker,
                )),
        )
        // Dual-Pane Body: Large Current Slide (left) + Next Slide Preview & Telemetry (right)
        .child(
            view()
                .flex_1()
                .flex_row()
                .gap_4()
                .p_4()
                // Left Pane: Large Current Slide + Live Ink Mirror
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .gap_2()
                        .child(
                            text("CURRENT SLIDE")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view()
                                .flex_1()
                                .rounded(px(10.0))
                                .bg(move || theme().sidebar)
                                .border_1()
                                .border_color(move || theme().border)
                                .items_center()
                                .justify_center()
                                .on_layout(move |b: &Bounds<Points>| {
                                    let bw = b.size.width.0;
                                    let bh = b.size.height.0;
                                    if bw > 0.0 && bh > 0.0 {
                                        let (pw, ph) = current_pane_size.get_untracked();
                                        if (bw - pw).abs() > 2.0 || (bh - ph).abs() > 2.0 {
                                            current_pane_size.set((bw, bh));
                                        }
                                    }
                                })
                                .child(when(
                                    move || current_page_opt().is_some(),
                                    move || {
                                        view()
                                            .relative()
                                            .w(move || px(cur_slide_dims().0))
                                            .h(move || px(cur_slide_dims().1))
                                            .rounded(px(4.0))
                                            .overflow_hidden()
                                            .bg(move || {
                                                if preview_dark.get() {
                                                    hsla(228.0 / 360.0, 0.185, 0.106, 1.0)
                                                } else {
                                                    white()
                                                }
                                            })
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .child({
                                                let spk_cur_cache = RgbaImageSrcCache::default();
                                                image(move || {
                                                    current_page_opt().map_or_else(
                                                        || ImageSrc::from(""),
                                                        |p| {
                                                            let is_dark = preview_dark.get();
                                                            let theme = if is_dark {
                                                                PreviewBackgroundTheme::Dark
                                                            } else {
                                                                PreviewBackgroundTheme::Original
                                                            };
                                                            resolve_themed_page_image_src(
                                                                &p,
                                                                theme,
                                                                is_dark,
                                                                preserve_images_in_dark.get(),
                                                                &spk_cur_cache,
                                                            )
                                                        },
                                                    )
                                                })
                                                .w(move || px(cur_slide_dims().0))
                                                .h(move || px(cur_slide_dims().1))
                                                .object_fit(ResizeMode::Contain)
                                                .style_when(
                                                    move || {
                                                        current_page_opt().is_some_and(|p| {
                                                            page_needs_css_dark_invert(
                                                                &p,
                                                                preview_dark.get(),
                                                                preserve_images_in_dark.get(),
                                                            )
                                                        })
                                                    },
                                                    |s| s.invert(0.89).hue_rotate(deg(180.0)),
                                                )
                                            })
                                            // Mirror active ink strokes cleanly on speaker view
                                            .child(
                                                view()
                                                    .absolute()
                                                    .inset_0()
                                                    .pointer_events(PointerEvents::None)
                                                    .child(each(
                                                        move || {
                                                            presentation.with(|p| {
                                                                flatten_ink_points(
                                                                    &p.strokes,
                                                                    &p.active_stroke,
                                                                )
                                                            })
                                                        },
                                                        |(id, _, _)| *id,
                                                        move |dot_sig, _| {
                                                            view()
                                                                .absolute()
                                                                .left(move || {
                                                                    let (_, nx, _) = dot_sig.get();
                                                                    px(nx * cur_slide_dims().0
                                                                        - 3.0)
                                                                })
                                                                .top(move || {
                                                                    let (_, _, ny) = dot_sig.get();
                                                                    px(ny * cur_slide_dims().1
                                                                        - 3.0)
                                                                })
                                                                .w(px(6.0))
                                                                .h(px(6.0))
                                                                .rounded(px(999.0))
                                                                .bg(hsla(
                                                                    48.0 / 360.0,
                                                                    0.98,
                                                                    0.56,
                                                                    0.72,
                                                                ))
                                                        },
                                                    )),
                                            )
                                    },
                                )),
                        ),
                )
                // Right Column: Next Slide Preview + Presenter Controls Summary
                .child(
                    view()
                        .w(px(320.0))
                        .flex_col()
                        .gap_3()
                        .child(
                            text("NEXT SLIDE PREVIEW")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view()
                                .h(px(240.0))
                                .rounded(px(10.0))
                                .bg(move || theme().sidebar)
                                .border_1()
                                .border_color(move || theme().border)
                                .items_center()
                                .justify_center()
                                .on_layout(move |b: &Bounds<Points>| {
                                    let bw = b.size.width.0;
                                    let bh = b.size.height.0;
                                    if bw > 0.0 && bh > 0.0 {
                                        let (pw, ph) = next_pane_size.get_untracked();
                                        if (bw - pw).abs() > 2.0 || (bh - ph).abs() > 2.0 {
                                            next_pane_size.set((bw, bh));
                                        }
                                    }
                                })
                                .child(when(
                                    move || next_page_opt().is_none(),
                                    move || {
                                        text("End of Presentation")
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().muted_foreground)
                                    },
                                ))
                                .child(when(
                                    move || next_page_opt().is_some(),
                                    move || {
                                        view()
                                            .w(move || px(next_slide_dims().0))
                                            .h(move || px(next_slide_dims().1))
                                            .rounded(px(4.0))
                                            .overflow_hidden()
                                            .bg(move || {
                                                if preview_dark.get() {
                                                    hsla(228.0 / 360.0, 0.185, 0.106, 1.0)
                                                } else {
                                                    white()
                                                }
                                            })
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .child({
                                                let spk_next_cache = RgbaImageSrcCache::default();
                                                image(move || {
                                                    next_page_opt().map_or_else(
                                                        || ImageSrc::from(""),
                                                        |p| {
                                                            let is_dark = preview_dark.get();
                                                            let theme = if is_dark {
                                                                PreviewBackgroundTheme::Dark
                                                            } else {
                                                                PreviewBackgroundTheme::Original
                                                            };
                                                            resolve_themed_page_image_src(
                                                                &p,
                                                                theme,
                                                                is_dark,
                                                                preserve_images_in_dark.get(),
                                                                &spk_next_cache,
                                                            )
                                                        },
                                                    )
                                                })
                                                .w(move || px(next_slide_dims().0))
                                                .h(move || px(next_slide_dims().1))
                                                .object_fit(ResizeMode::Contain)
                                                .style_when(
                                                    move || {
                                                        next_page_opt().is_some_and(|p| {
                                                            page_needs_css_dark_invert(
                                                                &p,
                                                                preview_dark.get(),
                                                                preserve_images_in_dark.get(),
                                                            )
                                                        })
                                                    },
                                                    |s| s.invert(0.89).hue_rotate(deg(180.0)),
                                                )
                                            })
                                    },
                                )),
                        )
                        // Presenter Shortcuts & Ink Summary Card
                        .child(
                            view()
                                .p_3()
                                .gap_2()
                                .flex_col()
                                .rounded(px(10.0))
                                .bg(move || theme().sidebar)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text("PRESENTER NOTES & SHORTCUTS")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text(move || {
                                        let strokes = presentation.with(|p| p.strokes.len());
                                        format!("Active slide ink strokes: {strokes}")
                                    })
                                    .text_xs()
                                    .text_color(move || theme().foreground),
                                )
                                .child(
                                    text("Right / Down / Space: Next slide")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text("Left / Up / PageUp: Previous slide")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text("Drag on stage: Highlighter pen | C: Clear ink")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text("Esc: Exit presentation")
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use ecclesia_typst::TextRun;

    use super::*;

    fn sample_svg_page(idx: usize, w_pt: f32, h_pt: f32) -> RenderedTypstPage {
        RenderedTypstPage::from_svg_file(
            idx,
            PathBuf::from(format!("page-{}.svg", idx + 1)),
            1024,
            w_pt,
            h_pt,
            1,
        )
    }

    #[test]
    fn virtualized_page_window_bounds_large_147_page_document() {
        let pages: Vec<RenderedTypstPage> =
            (0..147).map(|i| sample_svg_page(i, 612.0, 792.0)).collect();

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

        // Empty pages and fractional zoom windowing remain bounded and panic-free.
        assert_eq!(visible_page_window(&[], 0.0, 760.0, 100, false), (0, 0));
        let (flo, fhi) = visible_page_window_f32(&pages, y50, 760.0, 112.5, false);
        assert!(flo <= fhi && fhi < pages.len());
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

    #[test]
    fn search_preview_text_layers_matches_case_insensitively_across_pages() {
        let layers = vec![
            PageTextLayer {
                page_index: 0,
                width_pt: 612.0,
                height_pt: 792.0,
                runs: vec![
                    TextRun {
                        text: "Typst makes TYPST math effortless".to_owned(),
                        x_pt: 72.0,
                        y_pt: 100.0,
                        width_pt: 330.0,
                        height_pt: 14.0,
                        font_size_pt: 12.0,
                    },
                    TextRun {
                        text: "No match here".to_owned(),
                        x_pt: 72.0,
                        y_pt: 120.0,
                        width_pt: 120.0,
                        height_pt: 14.0,
                        font_size_pt: 12.0,
                    },
                ],
            },
            PageTextLayer {
                page_index: 2,
                width_pt: 612.0,
                height_pt: 792.0,
                runs: vec![TextRun {
                    text: "Final typst summary".to_owned(),
                    x_pt: 80.0,
                    y_pt: 240.0,
                    width_pt: 190.0,
                    height_pt: 14.0,
                    font_size_pt: 12.0,
                }],
            },
        ];

        let hits = search_preview_text_layers(&layers, "typst");
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].page_index, 0);
        assert_eq!(hits[1].page_index, 0);
        assert!(
            hits[1].x_pt > hits[0].x_pt,
            "second occurrence on same run must sit to the right of first"
        );
        assert_eq!(hits[2].page_index, 2);
        assert!((hits[2].y_pt - 240.0).abs() < 0.01);

        // Empty / whitespace queries produce zero matches.
        assert!(search_preview_text_layers(&layers, "").is_empty());
        assert!(search_preview_text_layers(&layers, "   ").is_empty());
    }

    #[test]
    fn search_preview_text_layers_handles_unicode_and_state_navigation() {
        let layers = vec![PageTextLayer {
            page_index: 1,
            width_pt: 612.0,
            height_pt: 792.0,
            runs: vec![TextRun {
                text: "Café résumé and CAFÉ".to_owned(),
                x_pt: 50.0,
                y_pt: 80.0,
                width_pt: 200.0,
                height_pt: 14.0,
                font_size_pt: 12.0,
            }],
        }];

        let mut st = PreviewSearchState {
            open: true,
            ..PreviewSearchState::default()
        };
        st.set_query("café".to_owned(), &layers);
        assert_eq!(st.matches.len(), 2);
        assert_eq!(st.match_counter_label(), "1 / 2");

        let second = st.next_match().expect("second hit");
        assert_eq!(st.active_idx, 1);
        assert_eq!(st.match_counter_label(), "2 / 2");
        assert!(second.x_pt > st.matches[0].x_pt);

        // Wrapping forward and backward.
        let wrapped = st.next_match().expect("wrapped to first");
        assert_eq!(st.active_idx, 0);
        assert_eq!(wrapped, st.matches[0]);

        let prev = st.prev_match().expect("wrapped to last");
        assert_eq!(st.active_idx, 1);
        assert_eq!(prev, st.matches[1]);
    }

    #[test]
    fn page_display_size_f32_supports_fractional_zoom_and_clamping() {
        let letter = sample_svg_page(0, 612.0, 792.0);
        let (w100, h100) = page_display_size_f32(&letter, 100.0, false);
        assert!((w100 - 460.0).abs() < 0.01);
        assert!((h100 - 460.0 * (792.0 / 612.0)).abs() < 0.1);

        // Fractional zoom scales smoothly without integer stair-stepping.
        let (w_frac, _) = page_display_size_f32(&letter, 112.5, false);
        assert!((w_frac - 460.0 * 1.125).abs() < 0.01);

        // Clamps below 50% and above 300%, and handles NaN safely.
        let (w_lo, _) = page_display_size_f32(&letter, 10.0, false);
        assert!((w_lo - 230.0).abs() < 0.01);
        let (w_hi, _) = page_display_size_f32(&letter, 999.0, false);
        assert!((w_hi - 1380.0).abs() < 0.01);
        let (w_nan, _) = page_display_size_f32(&letter, f32::NAN, false);
        assert!((w_nan - 460.0).abs() < 0.01);

        // Slide mode uses the wider 540pt base.
        let (w_slide, _) = page_display_size_f32(&letter, 100.0, true);
        assert!((w_slide - 540.0).abs() < 0.01);
    }

    #[test]
    fn compute_fit_width_and_fit_page_zoom_respect_viewport_bounds() {
        let letter = sample_svg_page(0, 612.0, 792.0);
        let fit_w = compute_fit_width_zoom(&letter, 600.0, false);
        let (rendered_w, _) = page_display_size_f32(&letter, fit_w, false);
        assert!(
            (rendered_w - (600.0 - PREVIEW_FIT_H_MARGIN_PX)).abs() < 0.5,
            "expected fitted width ≈ 564, got {rendered_w}"
        );

        // Short wide viewport must be height-limited by `compute_fit_page_zoom`.
        let fit_p = compute_fit_page_zoom(&letter, 900.0, 500.0, false);
        let (pw, ph) = page_display_size_f32(&letter, fit_p, false);
        assert!(pw <= 900.0 - PREVIEW_FIT_H_MARGIN_PX + 0.5);
        assert!(
            ph <= 500.0 - 2.0 * PREVIEW_OUTER_PAD_PX - PREVIEW_FIT_V_MARGIN_PX + 0.5,
            "expected fitted page height <= 472, got {ph}"
        );
        assert!(fit_p < compute_fit_width_zoom(&letter, 900.0, false));

        // Non-positive / NaN dimensions gracefully default to 100%.
        assert!((compute_fit_width_zoom(&letter, 0.0, false) - 100.0).abs() < 0.01);
        assert!((compute_fit_page_zoom(&letter, 800.0, f32::NAN, false) - 100.0).abs() < 0.01);
    }

    #[test]
    fn layout_split_and_presentation_state_behave_cleanly() {
        assert_eq!(PreviewLayoutSplit::default(), PreviewLayoutSplit::Split);
        assert_eq!(PreviewLayoutSplit::Split.label(), "Split");
        assert_eq!(
            PreviewLayoutSplit::Split.next(),
            PreviewLayoutSplit::PreviewOnly
        );
        assert_eq!(
            PreviewLayoutSplit::PreviewOnly.next(),
            PreviewLayoutSplit::EditorOnly
        );
        assert_eq!(
            PreviewLayoutSplit::EditorOnly.next(),
            PreviewLayoutSplit::Split
        );

        let mut pres = PresentationState::default();
        pres.start(1, 4);
        assert!(pres.open);
        assert_eq!(pres.current_slide, 1);
        pres.strokes.push(vec![(0.1, 0.2), (0.4, 0.5)]);
        pres.next_slide(4);
        assert_eq!(pres.current_slide, 2);
        assert!(pres.strokes.is_empty(), "changing slide clears slide ink");
        pres.prev_slide();
        assert_eq!(pres.current_slide, 1);

        pres.started_unix_s = 1_000;
        assert_eq!(pres.elapsed_mm_ss(1_125), "02:05");

        let slide = sample_svg_page(0, 720.0, 405.0);
        let (sw, sh) = fit_slide_in_stage(&slide, 1000.0, 600.0, 20.0);
        assert!((sw / sh - 16.0 / 9.0).abs() < 0.02);
        assert!(sw <= 960.0 + 0.1 && sh <= 560.0 + 0.1);
    }

    #[test]
    fn rgba_image_src_cache_reuses_unchanged_pages_prebuilds_themes_and_evicts_offscreen() {
        let white_black: Arc<[u8]> = Arc::from(vec![
            255, 255, 255, 255, // white paper
            0, 0, 0, 255, // black ink
            220, 40, 40, 255, // vivid red artwork
            255, 255, 255, 255, // white paper
        ]);
        let buf0 = RgbaPageBuffer::new(2, 2, 0xAAAA_0001, Arc::clone(&white_black))
            .expect("valid 2x2 RGBA page 0");
        let buf1 = RgbaPageBuffer::new(2, 2, 0xBBBB_0002, Arc::clone(&white_black))
            .expect("valid 2x2 RGBA page 1");
        let mut pages = vec![
            RenderedTypstPage::from_rgba_buffer(0, buf0, 595.0, 842.0, 1),
            RenderedTypstPage::from_rgba_buffer(1, buf1, 595.0, 842.0, 1),
        ];

        let cache = RgbaImageSrcCache::default();
        // Original theme: repeated resolves for an unchanged page return the EXACT same ImageSrc
        // (same `nsh-rgba://...` URI) so NSH hits its GPU bitmap cache with zero re-upload!
        let s0_a = resolve_themed_page_image_src(
            &pages[0],
            PreviewBackgroundTheme::Original,
            false,
            true,
            &cache,
        );
        let s0_b = resolve_themed_page_image_src(
            &pages[0],
            PreviewBackgroundTheme::Original,
            false,
            true,
            &cache,
        );
        assert_eq!(s0_a, s0_b);
        assert!(!themed_page_needs_css_dark_invert(
            &pages[0],
            PreviewBackgroundTheme::Original,
            false,
            true,
        ));

        // Before worker prebuild, Dark theme temporarily uses CSS invert fallback; after
        // `prebuild_themed_pages`, it attaches an exact in-memory themed RGBA buffer and disables
        // CSS invert with zero PNG files created on disk!
        assert!(themed_page_needs_css_dark_invert(
            &pages[0],
            PreviewBackgroundTheme::Dark,
            true,
            true,
        ));
        prebuild_themed_pages(&mut pages, PreviewBackgroundTheme::Dark, true, true);
        assert!(!themed_page_needs_css_dark_invert(
            &pages[0],
            PreviewBackgroundTheme::Dark,
            true,
            true,
        ));
        let (t, keep, tbuf) = pages[0]
            .themed_rgba_buffer
            .as_ref()
            .expect("worker attached in-memory Dark RGBA buffer");
        assert_eq!(*t, PreviewBackgroundTheme::Dark);
        assert!(*keep);
        // Dark paper (#1E1E1E), light ink (#DCDCDC), vivid red artwork preserved!
        assert_eq!(&tbuf.pixels[0..4], &[0x1E, 0x1E, 0x1E, 255]);
        assert_eq!(&tbuf.pixels[4..8], &[0xDC, 0xDC, 0xDC, 255]);
        assert_eq!(&tbuf.pixels[8..12], &[220, 40, 40, 255]);

        let dark_src = resolve_themed_page_image_src(
            &pages[0],
            PreviewBackgroundTheme::Dark,
            true,
            true,
            &cache,
        );
        assert_ne!(
            dark_src, s0_a,
            "switching to Dark theme produces a new ImageSrc::rgba"
        );

        // Caching page 1 and then scrolling window to [0, 0] evicts page 1's lease immediately.
        let _ = resolve_themed_page_image_src(
            &pages[1],
            PreviewBackgroundTheme::Dark,
            true,
            true,
            &cache,
        );
        assert_eq!(cache.0.borrow().len(), 2);
        cache.retain_visible(0, 0);
        assert_eq!(cache.0.borrow().len(), 1);
        assert!(cache.0.borrow().contains_key(&0));
    }

    #[test]
    fn exact_preview_pixel_per_pt_maps_1_to_1_across_zooms_and_hidpi_scales() {
        // 100% zoom on 100% DPI A4 page (460 DIPs -> clamped to >= 1.0 px/pt floor).
        assert!((exact_preview_pixel_per_pt(100.0, 595.28, false, 1.0) - 1.0).abs() < 0.01);
        // 266% Fit-Width on 150% Windows DPI: 460 * 2.66 * 1.5 = 1835.4 -> 1835 px / 595.28 pt ≈ 3.08 px/pt.
        let s_266_150 = exact_preview_pixel_per_pt(266.0, 595.28, false, 1.5);
        assert!(
            (s_266_150 - (1835.0 / 595.28)).abs() < 0.01,
            "expected exact 1:1 scale at 266% 150% DPI, got {s_266_150}"
        );
        // 266% Fit-Width on 200% Retina/4K DPI: 460 * 2.66 * 2.0 = 2447.2 -> 2447 px / 595.28 pt ≈ 4.11 px/pt.
        let s_266_200 = exact_preview_pixel_per_pt(266.0, 595.28, false, 2.0);
        assert!(
            (s_266_200 - (2447.0 / 595.28)).abs() < 0.01,
            "expected exact 1:1 scale at 266% 200% DPI, got {s_266_200}"
        );
        // Clamps safely at MAX_RENDER_PIXEL_PER_PT (6.0 px/pt = 432 PPI) and handles NaN.
        assert!(
            (exact_preview_pixel_per_pt(300.0, 595.28, false, 4.0) - MAX_RENDER_PIXEL_PER_PT).abs()
                < 0.01
        );
        assert!((exact_preview_pixel_per_pt(f32::NAN, 595.28, false, 1.0) - 1.0).abs() < 0.01);

        // High-zoom base scale caps at PREVIEW_HIGH_ZOOM_BASE_SCALE so full pages stay ~4.5 MiB
        // while cropped viewport bands carry the exact 1:1 physical pixels.
        assert!((preview_base_scale_for(1.80) - 1.80).abs() < 0.001);
        assert!((preview_base_scale_for(s_266_150) - PREVIEW_HIGH_ZOOM_BASE_SCALE).abs() < 0.001);

        // Physical-pixel snapping produces whole physical pixels horizontally AND vertically.
        let a4 = sample_svg_page(0, 595.28, 841.89);
        let (sw, sh) = page_display_size_snapped(&a4, 266.0, false, 1.5);
        assert!((sw * 1.5 - (sw * 1.5).round()).abs() < 0.001);
        assert!((sh * 1.5 - (sh * 1.5).round()).abs() < 0.001);

        // Visible viewport band covers ONLY the scrolled slice + overscan (much smaller than page).
        let bands = visible_page_bands_pt(&[a4], 0.0, 600.0, 266.0, false);
        assert_eq!(bands.len(), 1);
        assert_eq!(bands[0].0, 0);
        assert!(bands[0].1 <= 0.1);
        assert!(
            bands[0].2 < 520.0,
            "cropped band should cover < 65% of tall zoomed A4 page, got y1={}",
            bands[0].2
        );
    }

    #[test]
    fn preview_zoom_easier_is_frame_rate_independent_and_anchor_is_reversible() {
        let mut z60 = PreviewZoomEasier::new(100.0);
        z60.set_target(180.0);
        let mut z120 = PreviewZoomEasier::new(100.0);
        z120.set_target(180.0);

        let (_, p60) = z60.step_frame_dt(1.0);
        let _ = z120.step_frame_dt(0.5);
        let (_, p120) = z120.step_frame_dt(0.5);
        assert!(
            (p60 - p120).abs() < 0.02,
            "two 120 Hz steps ({p120}) must match one 60 Hz step ({p60})"
        );

        // Lossless floating-point `virtual_scroll_y` round-trip across 100% -> 220% -> 100%.
        let mut virtual_sy = 1_840.0_f32;
        let vh = 760.0_f32;
        let mut prev_pct = 100.0_f32;
        let mut zoom = PreviewZoomEasier::new(100.0);
        zoom.set_target(220.0);
        for _ in 0..80 {
            let (u, next_pct) = zoom.step_frame_dt(0.5);
            if !u {
                break;
            }
            virtual_sy = anchor_preview_scroll_y(virtual_sy, prev_pct, next_pct, vh);
            prev_pct = next_pct;
        }
        assert!(!zoom.animating);
        zoom.set_target(100.0);
        for _ in 0..80 {
            let (u, next_pct) = zoom.step_frame_dt(0.5);
            if !u {
                break;
            }
            virtual_sy = anchor_preview_scroll_y(virtual_sy, prev_pct, next_pct, vh);
            prev_pct = next_pct;
        }
        assert!(
            (virtual_sy - 1_840.0).abs() < 0.05,
            "lossless virtual_scroll_y must return cleanly to 1840.0 without sub-pixel drift (got {virtual_sy})"
        );
    }
}
