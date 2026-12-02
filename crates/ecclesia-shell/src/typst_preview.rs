//! Right-side VS Code-style continuous-scroll Typst Live Preview, Search, Pop-Out Window,
//! and Full-Screen Presentation + Speaker Mode console powered by:
//! - Persistent warm `typst watch` incremental rendering (high-DPI PNG / vector SVG with
//!   optional image-preserving Smart Dark Mode),
//! - Virtualized viewport windowing (only decodes visible pages ± 3 buffer pages, keeping RAM tiny
//!   and scrolling buttery smooth at 60+ fps even on 147+ page documents),
//! - Smooth 60/120 Hz fractional zoom via `SmoothZoomState`-compatible exponential easing +
//!   viewport-centered scroll anchoring,
//! - Smooth wheel glide (`scroll().smooth_wheel(true)`) + EcclesiaPDF-grade 16px/96px scrollbars,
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
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ecclesia_typst::{
    DetectedTool, InProcessCompileOutput, PageTextLayer, PreviewLinkHotspot, PreviewLinkTarget,
    RenderedTypstPage, SelectionHighlightRect, TypstPreviewResult, invert_png_preserving_images,
};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, compact_toolbar_icon_button, pill_badge, search_input,
    status_pill,
};
use ecclesia_ui::icons::{Icon, icon_view};
use nsh_base::{MarkdownOptions, button, input, text_view, theme};
use nsh_core::element::TouchClaim;
use nsh_core::geometry::{deg, point};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Per-frame exponential ease factor for 60Hz smooth preview zoom (mirrors `smooth_motion`).
const PREVIEW_ZOOM_EASE_FACTOR: f32 = 0.28;

/// Snap threshold in percentage points for smooth preview zoom convergence.
const PREVIEW_ZOOM_SNAP_PCT: f32 = 0.25;

/// Self-contained preview zoom easing state aligned with `smooth_motion::SmoothZoomState`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PreviewZoomEasier {
    current_pct: f32,
    target_pct: f32,
    animating: bool,
}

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

    fn nudge(&mut self, delta_pct: f32) {
        if !delta_pct.is_finite() {
            return;
        }
        self.set_target(self.target_pct + delta_pct);
    }

    fn step_frame(&mut self) -> (bool, f32) {
        if !self.animating {
            return (false, self.current_pct);
        }
        let diff = self.target_pct - self.current_pct;
        if diff.abs() < PREVIEW_ZOOM_SNAP_PCT {
            self.current_pct = self.target_pct;
            self.animating = false;
            return (true, self.current_pct);
        }
        let next = (self.current_pct + diff * PREVIEW_ZOOM_EASE_FACTOR).clamp(50.0, 300.0);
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
const PREVIEW_FIT_H_CHROME_PX: f32 = 36.0;

/// Extra vertical breathing room reserved when computing Fit-Page zoom.
const PREVIEW_FIT_V_CHROME_PX: f32 = 16.0;

/// Extra buffer pages kept mounted above and below the visible viewport window so scrolling
/// through 147+ page documents stays instantaneous with zero blank-page flashes.
const VIRTUAL_OVERSCAN_PAGES: usize = 3;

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

/// Computes the continuous zoom percentage (`50.0..=300.0`) that fits `page` cleanly across
/// `viewport_w` (accounting for preview padding and scrollbar clearance).
#[must_use]
pub fn compute_fit_width_zoom(page: &RenderedTypstPage, viewport_w: f32, slide_mode: bool) -> f32 {
    let _ = page;
    if !viewport_w.is_finite() || viewport_w <= 0.0 {
        return 100.0;
    }
    let base = if slide_mode { 540.0 } else { 460.0 };
    let avail_w = (viewport_w - PREVIEW_FIT_H_CHROME_PX).max(120.0);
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
    let avail_w = (viewport_w - PREVIEW_FIT_H_CHROME_PX).max(120.0);
    let avail_h = (viewport_h - 2.0 * PREVIEW_OUTER_PAD_PX - PREVIEW_FIT_V_CHROME_PX).max(120.0);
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

    for (idx, p) in pages.iter().enumerate() {
        let (_, h) = page_display_size_f32(p, zoom_pct, slide_mode);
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

/// Resolves the image URI/path for `page` under `(dark_mode, preserve_images_in_dark)` and
/// reports whether NSH's fast GPU CSS `invert + hue-rotate` filter should be applied.
///
/// When `dark_mode && preserve_images_in_dark && page.is_file_png()`, lazily writes and caches a
/// revision-scoped `.dark-preserve.png` sidecar using [`invert_png_preserving_images`] so
/// photographs, charts, and diagrams keep their natural colors while paper and text invert cleanly.
fn resolve_page_image_source(
    page: &RenderedTypstPage,
    dark_mode: bool,
    preserve_images_in_dark: bool,
) -> (String, bool) {
    if !dark_mode {
        return (page.image_source_uri(false), false);
    }
    if page.is_file_png() {
        if preserve_images_in_dark
            && let Some(path) = page.svg_path.as_deref()
            && let Some(preserved_path) = ensure_preserved_dark_png(path)
        {
            return (preserved_path.to_string_lossy().into_owned(), false);
        }
        return (page.image_source_uri(true), true);
    }
    (page.image_source_uri(true), false)
}

/// Fast non-decoding check for whether `page` needs NSH's CSS dark-mode inversion filter.
fn page_needs_css_dark_invert(
    page: &RenderedTypstPage,
    dark_mode: bool,
    preserve_images_in_dark: bool,
) -> bool {
    if !dark_mode || !page.is_file_png() {
        return false;
    }
    if preserve_images_in_dark
        && let Some(path) = page.svg_path.as_deref()
        && preserved_dark_sidecar_path(path).is_file()
    {
        return false;
    }
    true
}

fn preserved_dark_sidecar_path(png_path: &Path) -> PathBuf {
    let stem = png_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("page");
    png_path.with_file_name(format!("{stem}.dark-preserve.png"))
}

fn ensure_preserved_dark_png(png_path: &Path) -> Option<PathBuf> {
    let sidecar = preserved_dark_sidecar_path(png_path);
    if sidecar.is_file() {
        return Some(sidecar);
    }
    let bytes = std::fs::read(png_path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let inverted = invert_png_preserving_images(&bytes)?;
    std::fs::write(&sidecar, &inverted).ok()?;
    Some(sidecar)
}

/// Reactive signals driving the right-side Typst Live Preview pane, top/bottom chrome strips,
/// in-preview search, visual SyncTeX jump flash, and pop-out preview window.
#[derive(Clone, Copy)]
pub(crate) struct TypstPreviewSignals {
    pub live_state: Signal<TypstLiveState>,
    pub zoom_percent: Signal<u32>,
    pub zoom_f32: Signal<f32>,
    pub preview_dark: Signal<bool>,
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
    let preview_dark = sigs.preview_dark;
    let slide_mode = sigs.slide_mode;
    let icon_size_px = sigs.icon_size_px;
    let pinned_main = sigs.pinned_main;
    let search = sigs.search;
    let layout_split = sigs.layout_split;
    let toolbar_icon_px = move || (f32::from(icon_size_px.get()) * 0.84).clamp(13.0, 18.0);

    view()
        .test_id("typst-top-toolbar")
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink(0.0)
        // Group (8): Dark Mode, Slide Mode, Zoom Out / % / Zoom In, Fit Width, Fit Page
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
            move || zoom_percent.update(|z| *z = (*z + 15).min(300)),
        ))
        .child(compact_toolbar_icon_button(
            Icon::Maximize,
            toolbar_icon_px,
            "Fit Preview Page to Width",
            move || false,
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
                .on_press(on_cycle_layout)
                .h(px(24.0))
                .px(px(6.0))
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius * 0.55)
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .active(|s| s.opacity(0.82))
                .child(icon_view(Icon::LayoutGrid, 13.0))
                .child(
                    text(move || layout_split.get().label())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            button()
                .test_id("typst-html-preview-toggle")
                .accessibility_label("Toggle Live Typst HTML Preview Mode (Ctrl+Alt+H)")
                .selected(move || live_state.with(|s| s.html_preview_mode))
                .on_press(on_toggle_html_mode)
                .h(px(24.0))
                .px(px(6.0))
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius * 0.55)
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .selected_style(|s| s.bg(move || theme().primary))
                .active(|s| s.opacity(0.82))
                .child(
                    text(move || {
                        if live_state.with(|s| s.html_preview_mode) {
                            "HTML"
                        } else {
                            "Paged"
                        }
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if live_state.with(|s| s.html_preview_mode) {
                            theme().primary_foreground
                        } else {
                            theme().foreground
                        }
                    }),
                ),
        )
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
            scroll_ref.scroll_to(point(px(0.0), px(y)), true);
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
        .child(icon_view(Icon::BookOpen, 12.0))
        .child(
            text("TYPST LIVE PREVIEW (TINYMIST SYNC)")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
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
                            format!("{}p · {}ms · {mode}", s.pages.len(), s.compile_time_ms)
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
                    .on_press(on_click_diagnostics)
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(move || theme().radius * 0.5)
                    .bg(hsla(8.0 / 360.0, 0.80, 0.52, 0.18))
                    .border_1()
                    .border_color(hsla(8.0 / 360.0, 0.80, 0.52, 0.45))
                    .hover(|s| s.bg(hsla(8.0 / 360.0, 0.80, 0.52, 0.30)))
                    .child(
                        text(move || {
                            live_state.with(|s| {
                                let n = s.diagnostic_lines.len().max(1);
                                format!("{n} diag")
                            })
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(8.0 / 360.0, 0.86, 0.62, 1.0)),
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
                    .child(status_pill("×", "Cancel page jump", move || {
                        goto_open.set(false);
                    }))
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
    on_zoom_settled: impl Fn(usize, usize, f32) + Copy + 'static,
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
    on_zoom_settled: impl Fn(usize, usize, f32) + Copy + 'static,
    on_request_text_layers: impl Fn() + Copy + 'static,
    on_save_paths: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live_state = sigs.live_state;
    let zoom_percent = sigs.zoom_percent;
    let zoom_f32 = sigs.zoom_f32;
    let preview_dark = sigs.preview_dark;
    let preserve_images_in_dark = sigs.preserve_images_in_dark;
    let slide_mode = sigs.slide_mode;
    let selection = sigs.selection;
    let jump_flash = sigs.jump_flash;
    let search = sigs.search;
    let current_page = sigs.current_page;
    let viewport_size = sigs.viewport_size;
    let scroll_ref = sigs.scroll_ref;

    // Non-reactive scroll metrics + change-gated `visible_window`: `on_scroll` NEVER triggers
    // reactive re-evaluations per pixel; it only notifies when the visible `[lo, hi]` page window
    // or active page index crosses a page boundary (~0.5 Hz instead of 120 Hz!).
    let last_scroll_y = Rc::new(Cell::new(0.0_f32));
    let last_viewport_h = Rc::new(Cell::new(760.0_f32));
    let visible_window: Signal<(usize, usize)> = signal((0, VIRTUAL_OVERSCAN_PAGES + 2));

    // Smooth 60Hz zoom controller driving continuous fractional `zoom_f32` transitions with
    // viewport-centered scroll anchoring.
    let smooth_zoom = Rc::new(RefCell::new(PreviewZoomEasier::new(
        zoom_f32.get_untracked(),
    )));
    let zoom_pump_running = Rc::new(Cell::new(false));

    let kick_zoom_pump = {
        let smooth_ref = Rc::clone(&smooth_zoom);
        let running_ref = Rc::clone(&zoom_pump_running);
        let sy_ref = Rc::clone(&last_scroll_y);
        let vh_ref = Rc::clone(&last_viewport_h);
        move || {
            if running_ref.get() {
                return;
            }
            running_ref.set(true);
            let smooth = Rc::clone(&smooth_ref);
            let running = Rc::clone(&running_ref);
            let sy_cell = Rc::clone(&sy_ref);
            let vh_cell = Rc::clone(&vh_ref);
            spawn(async move {
                loop {
                    let prev_pct = zoom_f32.get_untracked();
                    let (updated, next_pct) = smooth.borrow_mut().step_frame();
                    if !updated {
                        break;
                    }
                    if (next_pct - prev_pct).abs() > 0.001 {
                        zoom_f32.set(next_pct);
                        let old_sy = sy_cell.get();
                        let anchored =
                            anchor_preview_scroll_y(old_sy, prev_pct, next_pct, vh_cell.get());
                        if (anchored - old_sy).abs() > 0.5 {
                            sy_cell.set(anchored);
                            scroll_ref.scroll_to(point(px(0.0), px(anchored)), false);
                        }
                    }
                    if !smooth.borrow().animating {
                        break;
                    }
                    next_frame().await;
                }
                running.set(false);
                // Trigger zoom-exact on-demand vector re-rasterization for visible pages once
                // the smooth zoom transition settles (crisp at 200%–300%+ zoom).
                let settled_pct = zoom_f32.get_untracked();
                let (lo, hi) = visible_window.get_untracked();
                let target_px_per_pt = ((settled_pct / 100.0) * 2.0).clamp(1.5, 6.0);
                on_zoom_settled(lo, hi, target_px_per_pt);
            });
        }
    };

    // Whenever discrete `zoom_percent` changes (toolbar +/- / Fit Width / Fit Page / shortcuts),
    // smoothly ease `zoom_f32` toward the new target without choppy jumps.
    {
        let smooth_eff = Rc::clone(&smooth_zoom);
        let kick_eff = kick_zoom_pump.clone();
        effect(move || {
            let target = zoom_percent.get() as f32;
            let cur = zoom_f32.get_untracked();
            if (target - cur).abs() >= PREVIEW_ZOOM_SNAP_PCT {
                {
                    let mut st = smooth_eff.borrow_mut();
                    st.current_pct = cur;
                    st.set_target(target);
                }
                kick_eff();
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
        scroll_ref.scroll_to(point(px(0.0), px(y)), true);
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

    let sy_on_scroll = Rc::clone(&last_scroll_y);
    let vh_on_scroll = Rc::clone(&last_viewport_h);
    let refresh_on_scroll = refresh_window.clone();
    let vh_on_layout = Rc::clone(&last_viewport_h);
    let refresh_on_layout = refresh_window;
    let smooth_on_wheel = Rc::clone(&smooth_zoom);
    let kick_on_wheel = kick_zoom_pump;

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
                    .child(compact_toolbar_icon_button(
                        Icon::Close,
                        move || 14.0,
                        "Close Preview Search",
                        move || false,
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
                    let bw = b.size.width.0;
                    let bh = b.size.height.0;
                    if bw > 0.0 && bh > 0.0 {
                        let (prev_w, prev_h) = viewport_size.get_untracked();
                        if (bw - prev_w).abs() > 1.0 || (bh - prev_h).abs() > 1.0 {
                            viewport_size.set((bw, bh));
                        }
                        vh_on_layout.set(bh);
                        refresh_on_layout();
                    }
                })
                .on_wheel(move |e: &WheelEvent| {
                    if e.modifiers.ctrl || e.modifiers.cmd {
                        let (_, dy) = e.delta.xy();
                        let delta_pct = if dy < 0.0 {
                            10.0_f32
                        } else if dy > 0.0 {
                            -10.0_f32
                        } else {
                            0.0_f32
                        };
                        if delta_pct.abs() > 0.0 {
                            let target_u32 = {
                                let mut st = smooth_on_wheel.borrow_mut();
                                st.current_pct = zoom_f32.get_untracked();
                                st.nudge(delta_pct);
                                st.target_pct.round().clamp(50.0, 300.0) as u32
                            };
                            zoom_percent.set(target_u32);
                            kick_on_wheel();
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
                        // Live Typst HTML Preview Mode (`typst.app` HtmlDocument export preview)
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
                                                    drop(set_clipboard(raw));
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
                                                let (w, _) = page_display_size_f32(
                                                    &p,
                                                    zoom_f32.get(),
                                                    slide_mode.get(),
                                                );
                                                px(w)
                                            };
                                            let page_h_fn = move || {
                                                let p = page_sig.get();
                                                let (_, h) = page_display_size_f32(
                                                    &p,
                                                    zoom_f32.get(),
                                                    slide_mode.get(),
                                                );
                                                px(h)
                                            };

                                            let local_to_page_pt = move |lx: f32, ly: f32| -> (f32, f32) {
                                                let p = page_sig.get_untracked();
                                                let (dw, dh) = page_display_size_f32(
                                                    &p,
                                                    zoom_f32.get_untracked(),
                                                    slide_mode.get_untracked(),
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
                                                    let (dw, dh) = page_display_size_f32(
                                                        &p,
                                                        zoom_f32.get_untracked(),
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
                                                                    true,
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
                                                // 1. Virtualized Direct-File Crisp High-DPI Page Image
                                                //    with optional Image-Preserving Smart Dark Mode
                                                .child(when(is_visible, move || {
                                                    image(move || {
                                                        let p = page_sig.get();
                                                        resolve_page_image_source(
                                                            &p,
                                                            preview_dark.get(),
                                                            preserve_images_in_dark.get(),
                                                        )
                                                        .0
                                                    })
                                                    .w(page_w_fn)
                                                    .h(page_h_fn)
                                                    .object_fit(ResizeMode::Contain)
                                                    .style_when(
                                                        move || {
                                                            page_sig.with(|p| {
                                                                page_needs_css_dark_invert(
                                                                    p,
                                                                    preview_dark.get(),
                                                                    preserve_images_in_dark.get(),
                                                                )
                                                            })
                                                        },
                                                        |s| s.invert(0.89).hue_rotate(deg(180.0)),
                                                    )
                                                }))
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
    let preview_dark = popout_sigs.preview_dark;
    let preserve_images_in_dark = popout_sigs.preserve_images_in_dark;
    let slide_mode = popout_sigs.slide_mode;
    let icon_size_px = popout_sigs.icon_size_px;
    let search = popout_sigs.search;
    let current_page = popout_sigs.current_page;
    let jump_flash = popout_sigs.jump_flash;
    let toolbar_icon_px = move || (f32::from(icon_size_px.get()) * 0.84).clamp(13.0, 18.0);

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
            popout_scroll_ref.scroll_to(point(px(0.0), px(y)), true);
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
                .h(px(36.0))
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
                            format!("Pg {cur} / {total} · {}ms", s.compile_time_ms)
                        }
                    })
                }))
                .child(view().flex_1())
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
                        status_pill(
                            move || {
                                if preserve_images_in_dark.get() {
                                    "Img: Keep"
                                } else {
                                    "Img: Invert"
                                }
                            },
                            "Toggle Image-Preserving Smart Dark Mode",
                            move || preserve_images_in_dark.update(|v| *v = !*v),
                        )
                    },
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
                        .accessibility_label("Reset Zoom to 100%")
                        .on_press(move || zoom_percent.set(100))
                        .h(px(22.0))
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(move || theme().accent))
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
                    move || zoom_percent.update(|z| *z = (*z + 15).min(300)),
                ))
                .child(compact_toolbar_icon_button(
                    Icon::Maximize,
                    toolbar_icon_px,
                    "Fit Preview to Width",
                    move || false,
                    move || {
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
            |_, _, _| {},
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
                            // Rendered Slide Image
                            .child(
                                image(move || {
                                    current_page_opt().map_or_else(String::new, |p| {
                                        resolve_page_image_source(
                                            &p,
                                            preview_dark.get(),
                                            preserve_images_in_dark.get(),
                                        )
                                        .0
                                    })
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
                                ),
                            )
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
                .bg(hsla(224.0 / 360.0, 0.22, 0.12, 0.92))
                .border_1()
                .border_color(hsla(0.0, 0.0, 1.0, 0.16))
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
                        .bg(hsla(0.0, 0.0, 1.0, 0.18)),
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
                .child(action_button("Exit (Esc)", ButtonVariant::Primary, on_exit)),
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
                .child(action_button(
                    "Close",
                    ButtonVariant::Ghost,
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
                                            .child(
                                                image(move || {
                                                    current_page_opt().map_or_else(
                                                        String::new,
                                                        |p| {
                                                            resolve_page_image_source(
                                                                &p,
                                                                preview_dark.get(),
                                                                preserve_images_in_dark.get(),
                                                            )
                                                            .0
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
                                                ),
                                            )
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
                                            .child(
                                                image(move || {
                                                    next_page_opt().map_or_else(String::new, |p| {
                                                        resolve_page_image_source(
                                                            &p,
                                                            preview_dark.get(),
                                                            preserve_images_in_dark.get(),
                                                        )
                                                        .0
                                                    })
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
                                                ),
                                            )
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
                                    text("Drag on stage: Highlighter pen · C: Clear ink")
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
            (rendered_w - (600.0 - PREVIEW_FIT_H_CHROME_PX)).abs() < 0.5,
            "expected fitted width ≈ 564, got {rendered_w}"
        );

        // Short wide viewport must be height-limited by `compute_fit_page_zoom`.
        let fit_p = compute_fit_page_zoom(&letter, 900.0, 500.0, false);
        let (pw, ph) = page_display_size_f32(&letter, fit_p, false);
        assert!(pw <= 900.0 - PREVIEW_FIT_H_CHROME_PX + 0.5);
        assert!(
            ph <= 500.0 - 2.0 * PREVIEW_OUTER_PAD_PX - PREVIEW_FIT_V_CHROME_PX + 0.5,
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
}
