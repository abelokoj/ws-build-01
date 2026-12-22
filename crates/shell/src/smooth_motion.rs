//! Frame-eased smooth scrolling and smooth zoom controllers for Ecclesia Editor.
//!
//! Provides pure-Rust 60/120 Hz exponential easing for both the code editor (via the
//! "Rewind-and-Ease" wheel glide algorithm around `nsh_base::editor()`) and the live
//! Typst preview pane, plus viewport-centered scroll anchoring during zoom transitions.

/// Default per-60Hz-frame exponential ease factor for smooth scrolling (`0.24`).
pub const DEFAULT_SCROLL_EASE_FACTOR: f32 = 0.24;

/// Distance in logical pixels below which smooth scrolling snaps cleanly to `target_y`.
pub const SCROLL_SNAP_THRESHOLD_PX: f32 = 0.25;

/// Precision touchpad micro-step threshold in logical pixels: when idle, tiny OS-smoothed
/// trackpad deltas at or below this magnitude pass straight through 1:1 without a frame-0 rewind.
pub const MICRO_WHEEL_PASSTHROUGH_PX: f32 = 6.0;

/// Tolerance in logical pixels when matching an observed `on_scroll` callback against our most
/// recently commanded programmatic scroll offset (accounting for sub-pixel/DPI rounding).
const COMMANDED_ECHO_TOLERANCE_PX: f32 = 1.75;

/// Upper cap on pending programmatic `on_scroll` echo suppressions. NSH coalesces platform scroll
/// reports to at most one per rendered frame (plus at most one synchronous `Editor` state report),
/// so bounding this prevents counter drift when intermediate `scroll_to` calls are coalesced.
const MAX_PENDING_ECHO_SUPPRESSIONS: u32 = 2;

/// Default code editor font size in points.
pub const DEFAULT_EDITOR_FONT_PT: f32 = 13.0;

/// Minimum allowed code editor font size in points.
pub const MIN_EDITOR_FONT_PT: f32 = 8.0;

/// Maximum allowed code editor font size in points.
pub const MAX_EDITOR_FONT_PT: f32 = 32.0;

/// Default Typst preview zoom percentage.
pub const DEFAULT_PREVIEW_ZOOM_PCT: f32 = 100.0;

/// Minimum allowed Typst preview zoom percentage.
pub const MIN_PREVIEW_ZOOM_PCT: f32 = 50.0;

/// Maximum allowed Typst preview zoom percentage.
pub const MAX_PREVIEW_ZOOM_PCT: f32 = 300.0;

/// Per-frame exponential ease factor for smooth editor and preview zoom (`0.28`).
pub const ZOOM_EASE_FACTOR: f32 = 0.28;

/// Snap threshold in points for editor font zoom convergence.
pub const EDITOR_ZOOM_SNAP_PT: f32 = 0.04;

/// Snap threshold in percentage points for preview zoom convergence.
pub const PREVIEW_ZOOM_SNAP_PCT: f32 = 0.25;

/// Idle window (ms) after the last zoom input (`Ctrl+=`, `Ctrl+-`, `Ctrl+Wheel`) before the
/// 120 Hz GPU compositor scale transform commits into a single crisp vector/font relayout.
pub const GPU_ZOOM_SETTLE_DEBOUNCE_MS: u64 = 140;

/// Upper live GPU-scale ratio before an intermediate crisp commit refreshes text/pages during
/// long continuous zoom-in gestures (keeps text and pages sharp without stalling mid-gesture).
pub const GPU_ZOOM_COMMIT_RATIO_HIGH: f32 = 1.65;

/// Lower live GPU-scale ratio before an intermediate crisp commit refreshes text/pages during
/// long continuous zoom-out gestures.
pub const GPU_ZOOM_COMMIT_RATIO_LOW: f32 = 0.62;

/// Critically damped GPU compositor spring (`zeta ~= 1.0`, `frame_rate: None` = full display
/// 120/144/240 Hz refresh rate) used to animate live zoom scale transforms on the compositor
/// thread with zero main-thread layout or text re-shaping work per frame.
#[must_use]
pub const fn gpu_zoom_spring() -> nsh_core::prelude::Spring {
    nsh_core::prelude::Spring {
        stiffness: 420.0,
        damping: 41.0,
        mass: 1.0,
        velocity: None,
        frame_rate: None,
    }
}

/// Converts a platform [`nsh_core::WheelDelta`] from `Ctrl + Wheel` (notched mouse wheel,
/// high-resolution free-spin wheel, or precision touchpad pinch) into signed zoom notches
/// (`+1.0` = one standard notch zooming in, `-1.0` = one standard notch zooming out).
///
/// Preserves exact proportional magnitude for high-resolution `Points` deltas so precision
/// wheels and touchpads glide smoothly instead of slamming to min/max zoom.
#[must_use]
pub fn wheel_delta_to_zoom_notches(delta: nsh_core::WheelDelta) -> f32 {
    let (_, dy) = delta.xy();
    if !dy.is_finite() || dy.abs() < 0.01 {
        return 0.0;
    }
    match delta {
        nsh_core::WheelDelta::Lines(_) => {
            let raw = -dy / 3.0;
            if raw.abs() < 0.5 {
                raw.signum() * 0.5
            } else {
                raw.clamp(-4.0, 4.0)
            }
        }
        nsh_core::WheelDelta::Points(_) => (-dy / 48.0).clamp(-3.0, 3.0),
    }
}

/// Computes the vertical GPU translation (`ty`) that keeps content coordinate `anchor_cy`
/// visually pinned at the exact same viewport pixel while scaling by `scale` around a
/// top-center (`y = 0`) transform origin: `scale * anchor_cy + ty == anchor_cy`.
#[must_use]
pub fn compute_gpu_zoom_translate_y(scale: f32, anchor_cy: f32) -> f32 {
    if !scale.is_finite() || !anchor_cy.is_finite() {
        return 0.0;
    }
    (1.0 - scale) * anchor_cy.max(0.0)
}

/// Pure-Rust smooth vertical scroll controller supporting the "Rewind-and-Ease" algorithm
/// for `nsh_base::editor()` as well as programmatic smooth glides (Go to Line, Outline, SyncTeX).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothScrollState {
    /// Current visually displayed vertical scroll offset in logical pixels.
    pub visual_y: f32,
    /// Target vertical scroll offset being eased toward in logical pixels.
    pub target_y: f32,
    /// Maximum scrollable vertical offset (`(content_height - viewport_height).max(0.0)`).
    pub max_y: f32,
    /// Whether an active smooth scroll animation is currently running.
    pub animating: bool,
    /// Count of upcoming `on_scroll` callbacks caused by our own programmatic `scroll_to`
    /// calls that should be ignored rather than treated as external scrollbar drags.
    pub suppress_next_scroll_events: u32,
    /// Most recent vertical offset commanded programmatically (`set_scroll_offset` / `scroll_to`),
    /// used to distinguish genuine external user scrolls from coalesced or delayed echoes.
    pub last_commanded_y: Option<f32>,
    /// Whether a non-Ctrl mouse wheel impulse was recently observed and awaits absorption
    /// from the platform editor's discrete scroll jump.
    pub wheel_pending: bool,
}

impl Default for SmoothScrollState {
    fn default() -> Self {
        Self::new()
    }
}

impl SmoothScrollState {
    /// Creates an idle smooth scroll state positioned at the top (`0.0`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            visual_y: 0.0,
            target_y: 0.0,
            max_y: 0.0,
            animating: false,
            suppress_next_scroll_events: 0,
            last_commanded_y: None,
            wheel_pending: false,
        }
    }

    /// Records that a non-Ctrl vertical mouse wheel impulse just fired.
    ///
    /// Ignores zero or non-finite deltas (such as horizontal-only wheel events).
    pub fn on_wheel_impulse(&mut self, delta_y: f32) {
        if delta_y.is_finite() && delta_y.abs() > f32::EPSILON {
            self.wheel_pending = true;
        }
    }

    /// Consumes one suppressed programmatic `on_scroll` echo if pending.
    ///
    /// Returns `true` when the callback should be ignored as our own programmatic echo.
    pub fn consume_suppressed_scroll_event(&mut self) -> bool {
        if self.suppress_next_scroll_events > 0 {
            self.suppress_next_scroll_events -= 1;
            if !self.animating && self.suppress_next_scroll_events == 0 {
                self.last_commanded_y = None;
            }
            true
        } else {
            false
        }
    }

    /// Records an explicit programmatic `set_scroll_offset` / `scroll_to` command (such as
    /// zoom-anchor adjustment or frame-0 hold before a smooth jump) so its echo is absorbed
    /// without drifting `suppress_next_scroll_events` on no-op or coalesced updates.
    pub fn record_programmatic_scroll(&mut self, commanded_y: f32, max_y: f32) {
        let clamped_max = sanitize_max_y(max_y);
        let clamped_y = sanitize_offset(commanded_y, clamped_max);
        self.max_y = clamped_max;
        self.queue_commanded_echo(clamped_y);
    }

    /// Processes an `on_scroll` callback observed from the platform scroll container when no
    /// discrete wheel rewind is pending.
    ///
    /// Returns `true` if `observed_y` matched our pending programmatic `last_commanded_y` echo
    /// (leaving any active glide untouched). Returns `false` and immediately cancels any active
    /// programmatic glide if `observed_y` came from external user input (wheel, touchpad,
    /// scrollbar thumb drag, or keyboard navigation), even if stale echo suppressions remained.
    pub fn on_observed_scroll(&mut self, observed_y: f32, max_y: f32) -> bool {
        let clamped_max = sanitize_max_y(max_y);
        let safe_observed = sanitize_offset(observed_y, clamped_max);
        self.max_y = clamped_max;

        if self.suppress_next_scroll_events > 0
            && self.matches_commanded_echo(safe_observed, clamped_max)
        {
            let _ = self.consume_suppressed_scroll_event();
            return true;
        }

        self.cancel_on_external_scroll(safe_observed, clamped_max);
        false
    }

    fn queue_commanded_echo(&mut self, commanded_y: f32) {
        let distinct = self
            .last_commanded_y
            .is_none_or(|prev| (prev - commanded_y).abs() > 1e-3);
        self.last_commanded_y = Some(commanded_y);
        if distinct || self.suppress_next_scroll_events == 0 {
            self.suppress_next_scroll_events =
                (self.suppress_next_scroll_events + 1).min(MAX_PENDING_ECHO_SUPPRESSIONS);
        }
    }

    fn matches_commanded_echo(&self, observed_y: f32, clamped_max: f32) -> bool {
        match self.last_commanded_y {
            Some(cmd_y) => {
                let clamped_cmd = cmd_y.clamp(0.0, clamped_max);
                (observed_y - cmd_y).abs() <= COMMANDED_ECHO_TOLERANCE_PX
                    || (observed_y - clamped_cmd).abs() <= COMMANDED_ECHO_TOLERANCE_PX
            }
            None => true,
        }
    }

    /// Implements the "Rewind-and-Ease" wheel absorption step for `nsh_base::editor()`.
    ///
    /// - When `wheel_pending` is `true`, absorbs the platform's discrete jump from
    ///   `prev_visual_y` to `jumped_y`, accumulates `target_y` (or immediately reverses
    ///   direction when scrolling opposite to an active glide), marks `animating = true`,
    ///   increments `suppress_next_scroll_events` for the frame-0 rewind, and returns
    ///   `Some(self.visual_y)` so the caller can hold the visual offset steady on frame 0.
    /// - When `wheel_pending` is `false`:
    ///   - If a suppressed programmatic scroll echo is pending, consumes it and returns `None`.
    ///   - Otherwise treats the jump as an external scroll (scrollbar drag, PageUp/PageDown,
    ///     caret reveal), cancels any active glide via [`Self::cancel_on_external_scroll`],
    ///     and returns `None`.
    #[must_use]
    pub fn absorb_platform_step(
        &mut self,
        prev_visual_y: f32,
        jumped_y: f32,
        max_y: f32,
    ) -> Option<f32> {
        let clamped_max = sanitize_max_y(max_y);
        self.max_y = clamped_max;

        if !self.wheel_pending {
            let _ = self.on_observed_scroll(jumped_y, clamped_max);
            return None;
        }

        self.wheel_pending = false;

        let safe_prev = sanitize_offset(prev_visual_y, clamped_max);
        let safe_jumped = sanitize_offset(jumped_y, clamped_max);
        let step = safe_jumped - safe_prev;

        if step.abs() <= f32::EPSILON {
            if !self.animating {
                self.visual_y = safe_prev;
                self.target_y = safe_prev;
            }
            return None;
        }

        // Precision OS-smoothed trackpad micro-deltas when idle: apply 1:1 directly without
        // rewinding back to `safe_prev`, eliminating high-frequency touchpad rewind jitter.
        if !self.animating && step.abs() <= MICRO_WHEEL_PASSTHROUGH_PX {
            self.visual_y = safe_jumped;
            self.target_y = safe_jumped;
            self.suppress_next_scroll_events = 0;
            self.last_commanded_y = None;
            return None;
        }

        if !self.animating {
            self.visual_y = safe_prev;
            self.target_y = safe_prev;
        } else {
            self.visual_y = self.visual_y.clamp(0.0, clamped_max);
            self.target_y = self.target_y.clamp(0.0, clamped_max);
        }

        let remaining = self.target_y - self.visual_y;
        let next_target = if self.animating && remaining * step < 0.0 {
            // Rapid opposite-direction wheel reversal: drop stale residual momentum
            // and reverse immediately from the current visual position.
            (self.visual_y + step).clamp(0.0, clamped_max)
        } else {
            (self.target_y + step).clamp(0.0, clamped_max)
        };

        self.target_y = next_target;

        if (self.target_y - self.visual_y).abs() < SCROLL_SNAP_THRESHOLD_PX {
            self.visual_y = self.target_y;
            self.animating = false;
            return None;
        }

        self.animating = true;
        self.queue_commanded_echo(self.visual_y);
        Some(self.visual_y)
    }

    /// Accumulates a direct pixel wheel delta into `target_y` (useful for custom scroll views
    /// such as the Typst preview pane that handle wheel deltas without a rewind step).
    pub fn apply_direct_wheel_delta(&mut self, delta_y: f32, max_y: f32) {
        if !delta_y.is_finite() || delta_y.abs() <= f32::EPSILON {
            return;
        }
        let clamped_max = sanitize_max_y(max_y);
        self.max_y = clamped_max;
        self.visual_y = self.visual_y.clamp(0.0, clamped_max);
        self.target_y = self.target_y.clamp(0.0, clamped_max);

        let remaining = self.target_y - self.visual_y;
        let next_target = if self.animating && remaining * delta_y < 0.0 {
            (self.visual_y + delta_y).clamp(0.0, clamped_max)
        } else {
            (self.target_y + delta_y).clamp(0.0, clamped_max)
        };

        self.target_y = next_target;
        if (self.target_y - self.visual_y).abs() < SCROLL_SNAP_THRESHOLD_PX {
            self.visual_y = self.target_y;
            self.animating = false;
        } else {
            self.animating = true;
        }
    }

    /// Advances the smooth scroll animation by one frame.
    ///
    /// `dt_factor` is the frame duration normalized to a 60 Hz frame (`1.0` at 60 Hz,
    /// `0.5` at 120 Hz). Computes frame-rate-independent exponential easing
    /// `factor = 1.0 - (1.0 - 0.24).powf(dt_factor)` (`0.24` at 60 Hz) and snaps cleanly
    /// to `target_y` when `|target_y - visual_y| < 0.35`.
    ///
    /// Returns `Some(next_visual_y)` whenever the scroll offset changed (including the
    /// final snap frame) and increments `suppress_next_scroll_events` so the resulting
    /// programmatic `scroll_to` callback echo is ignored. Returns `None` when idle.
    #[must_use]
    pub fn step_frame(&mut self, dt_factor: f32) -> Option<f32> {
        if !self.animating {
            return None;
        }

        let clamped_max = sanitize_max_y(self.max_y);
        self.max_y = clamped_max;
        self.target_y = self.target_y.clamp(0.0, clamped_max);
        self.visual_y = self.visual_y.clamp(0.0, clamped_max);
        let prev_y = self.visual_y;

        let diff = self.target_y - self.visual_y;
        if diff.abs() < SCROLL_SNAP_THRESHOLD_PX {
            self.visual_y = self.target_y;
            self.animating = false;
            if (self.visual_y - prev_y).abs() > 1e-4 {
                self.queue_commanded_echo(self.visual_y);
            }
            return Some(self.visual_y);
        }

        let dt = if dt_factor.is_finite() && dt_factor > 0.0 {
            dt_factor.clamp(0.05, 4.0)
        } else {
            1.0
        };
        let factor = 1.0 - (1.0 - DEFAULT_SCROLL_EASE_FACTOR).powf(dt);
        let next_y = (self.visual_y + diff * factor).clamp(0.0, clamped_max);

        if (self.target_y - next_y).abs() < SCROLL_SNAP_THRESHOLD_PX {
            self.visual_y = self.target_y;
            self.animating = false;
        } else {
            self.visual_y = next_y;
        }

        if (self.visual_y - prev_y).abs() > 1e-4 {
            self.queue_commanded_echo(self.visual_y);
        }
        Some(self.visual_y)
    }

    /// Cancels any active smooth glide immediately when an external scroll occurs
    /// (such as scrollbar thumb dragging, PageUp/PageDown, or caret auto-scroll),
    /// synchronizing `visual_y = target_y = actual_y`.
    pub fn cancel_on_external_scroll(&mut self, actual_y: f32, max_y: f32) {
        let clamped_max = sanitize_max_y(max_y);
        let clamped_y = sanitize_offset(actual_y, clamped_max);
        self.max_y = clamped_max;
        self.visual_y = clamped_y;
        self.target_y = clamped_y;
        self.animating = false;
        self.wheel_pending = false;
        self.suppress_next_scroll_events = 0;
        self.last_commanded_y = None;
    }

    /// Initiates a smooth glide to a programmatic destination offset (Go to Line,
    /// Outline heading click, SyncTeX forward/inverse jump, etc.).
    pub fn scroll_smoothly_to(&mut self, dest_y: f32, max_y: f32) {
        let clamped_max = sanitize_max_y(max_y);
        let clamped_dest = sanitize_offset(dest_y, clamped_max);
        self.max_y = clamped_max;
        self.visual_y = self.visual_y.clamp(0.0, clamped_max);
        self.target_y = clamped_dest;
        self.wheel_pending = false;

        if (self.target_y - self.visual_y).abs() < SCROLL_SNAP_THRESHOLD_PX {
            self.visual_y = self.target_y;
            self.animating = false;
        } else {
            self.animating = true;
        }
    }
}

/// Smooth zoom controller for both the code editor font size (`8.0..=32.0 pt`) and the
/// Typst live preview zoom percentage (`50.0..=300.0%`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothZoomState {
    /// Currently displayed code editor font size in points.
    pub current_font_pt: f32,
    /// Target code editor font size in points.
    pub target_font_pt: f32,
    /// Currently displayed Typst preview zoom percentage.
    pub current_preview_pct: f32,
    /// Target Typst preview zoom percentage.
    pub target_preview_pct: f32,
    /// Whether either zoom track is actively easing toward its target.
    pub animating: bool,
}

impl Default for SmoothZoomState {
    fn default() -> Self {
        Self::new()
    }
}

impl SmoothZoomState {
    /// Creates a new zoom controller at default scales (`13.0 pt` editor, `100.0%` preview).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current_font_pt: DEFAULT_EDITOR_FONT_PT,
            target_font_pt: DEFAULT_EDITOR_FONT_PT,
            current_preview_pct: DEFAULT_PREVIEW_ZOOM_PCT,
            target_preview_pct: DEFAULT_PREVIEW_ZOOM_PCT,
            animating: false,
        }
    }

    /// Creates a new zoom controller initialized to custom clamped starting scales.
    #[must_use]
    pub fn with_initial(font_pt: f32, preview_pct: f32) -> Self {
        let clamped_font = clamp_font_pt(font_pt);
        let clamped_preview = clamp_preview_pct(preview_pct);
        Self {
            current_font_pt: clamped_font,
            target_font_pt: clamped_font,
            current_preview_pct: clamped_preview,
            target_preview_pct: clamped_preview,
            animating: false,
        }
    }

    /// Nudges the target code editor font size by `delta_pt` (supports fractional steps
    /// for silky `Ctrl+Wheel` and `Ctrl+=`/`Ctrl+-` zoom) clamped to `8.0..=32.0 pt`.
    pub fn nudge_editor_zoom(&mut self, delta_pt: f32) {
        if !delta_pt.is_finite() {
            return;
        }
        self.target_font_pt = clamp_font_pt(self.target_font_pt + delta_pt);
        self.refresh_animating();
    }

    /// Sets an explicit target code editor font size clamped to `8.0..=32.0 pt`.
    pub fn set_editor_zoom_target(&mut self, font_pt: f32) {
        if !font_pt.is_finite() {
            return;
        }
        self.target_font_pt = clamp_font_pt(font_pt);
        self.refresh_animating();
    }

    /// Smoothly eases the code editor font size back to the default `13.0 pt`.
    pub fn reset_editor_zoom(&mut self) {
        self.target_font_pt = DEFAULT_EDITOR_FONT_PT;
        self.refresh_animating();
    }

    /// Nudges the target Typst preview zoom percentage by `delta_pct`, clamped to
    /// `50.0..=300.0%`.
    pub fn nudge_preview_zoom(&mut self, delta_pct: f32) {
        if !delta_pct.is_finite() {
            return;
        }
        self.target_preview_pct = clamp_preview_pct(self.target_preview_pct + delta_pct);
        self.refresh_animating();
    }

    /// Sets an explicit target Typst preview zoom percentage clamped to `50.0..=300.0%`.
    pub fn set_preview_zoom_target(&mut self, pct: f32) {
        if !pct.is_finite() {
            return;
        }
        self.target_preview_pct = clamp_preview_pct(pct);
        self.refresh_animating();
    }

    /// Smoothly eases the Typst preview zoom back to the default `100.0%`.
    pub fn reset_preview_zoom(&mut self) {
        self.target_preview_pct = DEFAULT_PREVIEW_ZOOM_PCT;
        self.refresh_animating();
    }

    /// Advances both editor font zoom and preview zoom by one animation frame using
    /// exponential easing (`factor = 0.28`), snapping editor zoom below `0.04 pt` and
    /// preview zoom below `0.25%`.
    ///
    /// Returns `(updated, current_font_pt, current_preview_pct)`. `updated` is `true`
    /// for every frame that changed either value (including the final snap frame, after
    /// which `self.animating` becomes `false`) and `false` once completely idle.
    #[must_use]
    pub fn step_frame(&mut self) -> (bool, f32, f32) {
        self.step_frame_dt(1.0)
    }

    /// Frame-rate-independent variant of [`Self::step_frame`] normalized to a 60 Hz frame
    /// (`dt_factor == 1.0` at 60 Hz, `0.5` at 120 Hz).
    #[must_use]
    pub fn step_frame_dt(&mut self, dt_factor: f32) -> (bool, f32, f32) {
        if !self.animating {
            return (false, self.current_font_pt, self.current_preview_pct);
        }

        let dt = if dt_factor.is_finite() && dt_factor > 0.0 {
            dt_factor.clamp(0.05, 4.0)
        } else {
            1.0
        };
        let ease = 1.0 - (1.0 - ZOOM_EASE_FACTOR).powf(dt);

        let font_diff = self.target_font_pt - self.current_font_pt;
        let font_active = if font_diff.abs() < EDITOR_ZOOM_SNAP_PT {
            self.current_font_pt = self.target_font_pt;
            false
        } else {
            let next = clamp_font_pt(self.current_font_pt + font_diff * ease);
            if (self.target_font_pt - next).abs() < EDITOR_ZOOM_SNAP_PT {
                self.current_font_pt = self.target_font_pt;
                false
            } else {
                self.current_font_pt = next;
                true
            }
        };

        let preview_diff = self.target_preview_pct - self.current_preview_pct;
        let preview_active = if preview_diff.abs() < PREVIEW_ZOOM_SNAP_PCT {
            self.current_preview_pct = self.target_preview_pct;
            false
        } else {
            let next = clamp_preview_pct(self.current_preview_pct + preview_diff * ease);
            if (self.target_preview_pct - next).abs() < PREVIEW_ZOOM_SNAP_PCT {
                self.current_preview_pct = self.target_preview_pct;
                false
            } else {
                self.current_preview_pct = next;
                true
            }
        };

        self.animating = font_active || preview_active;
        (true, self.current_font_pt, self.current_preview_pct)
    }

    /// Computes the new vertical scroll offset that keeps the viewport reading center
    /// anchored in place across a scale transition from `old_scale` to `new_scale`.
    ///
    /// Formula:
    /// `((old_scroll_y + viewport_h * 0.5) * (new_scale / old_scale) - viewport_h * 0.5).max(0.0)`
    #[must_use]
    pub fn compute_anchored_scroll_y(
        old_scroll_y: f32,
        old_scale: f32,
        new_scale: f32,
        viewport_h: f32,
    ) -> f32 {
        compute_anchored_scroll_y(old_scroll_y, old_scale, new_scale, viewport_h)
    }

    fn refresh_animating(&mut self) {
        let font_pending =
            (self.target_font_pt - self.current_font_pt).abs() >= EDITOR_ZOOM_SNAP_PT;
        let preview_pending =
            (self.target_preview_pct - self.current_preview_pct).abs() >= PREVIEW_ZOOM_SNAP_PCT;

        if !font_pending {
            self.current_font_pt = self.target_font_pt;
        }
        if !preview_pending {
            self.current_preview_pct = self.target_preview_pct;
        }
        self.animating = font_pending || preview_pending;
    }
}

/// Computes the new vertical scroll offset that preserves the reading center point
/// across a zoom scale transition (`old_scale -> new_scale`).
#[must_use]
pub fn compute_anchored_scroll_y(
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
    let ratio = new_scale / old_scale;
    ((safe_scroll + half_view) * ratio - half_view).max(0.0)
}

fn sanitize_max_y(max_y: f32) -> f32 {
    if max_y.is_finite() {
        max_y.max(0.0)
    } else {
        0.0
    }
}

fn sanitize_offset(y: f32, max_y: f32) -> f32 {
    if y.is_finite() {
        y.clamp(0.0, max_y)
    } else {
        0.0
    }
}

fn clamp_font_pt(pt: f32) -> f32 {
    if pt.is_finite() {
        pt.clamp(MIN_EDITOR_FONT_PT, MAX_EDITOR_FONT_PT)
    } else {
        DEFAULT_EDITOR_FONT_PT
    }
}

fn clamp_preview_pct(pct: f32) -> f32 {
    if pct.is_finite() {
        pct.clamp(MIN_PREVIEW_ZOOM_PCT, MAX_PREVIEW_ZOOM_PCT)
    } else {
        DEFAULT_PREVIEW_ZOOM_PCT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_accumulation_rewinds_and_eases_smoothly_to_target() {
        let mut s = SmoothScrollState::new();
        let max_y = 2_000.0;

        // Notch 1: platform jumps 0 -> 90 px.
        s.on_wheel_impulse(120.0);
        assert!(s.wheel_pending);
        let rewind1 = s.absorb_platform_step(0.0, 90.0, max_y);
        assert_eq!(rewind1, Some(0.0));
        assert!(s.animating);
        assert!(!s.wheel_pending);
        assert!((s.target_y - 90.0).abs() < 1e-4);
        assert_eq!(s.suppress_next_scroll_events, 1);

        // Echo from rewind scroll_to(0.0) is suppressed without cancelling animation.
        assert_eq!(s.absorb_platform_step(90.0, 0.0, max_y), None);
        assert!(s.animating);
        assert_eq!(s.suppress_next_scroll_events, 0);

        // Step 1 frame at 60 Hz (dt_factor = 1.0 -> factor = 0.24).
        let frame1 = s.step_frame(1.0).expect("should animate on frame 1");
        assert!((frame1 - 21.6).abs() < 1e-3, "expected 21.6, got {frame1}");
        assert_eq!(s.absorb_platform_step(0.0, frame1, max_y), None);

        // Notch 2 while still animating: platform jumps from visual_y by another +90 px.
        s.on_wheel_impulse(120.0);
        let rewind2 = s.absorb_platform_step(frame1, frame1 + 90.0, max_y);
        assert_eq!(rewind2, Some(frame1));
        assert!(
            (s.target_y - 180.0).abs() < 1e-3,
            "targets should accumulate to 180.0, got {}",
            s.target_y
        );

        // Run frames until smooth convergence.
        let mut steps = 0;
        let mut last_y = frame1;
        while let Some(next_y) = s.step_frame(1.0) {
            assert!(next_y >= last_y, "must advance monotonically toward target");
            last_y = next_y;
            steps += 1;
            assert!(steps < 120, "must converge promptly");
        }
        assert!(!s.animating);
        assert!((s.visual_y - 180.0).abs() < 1e-4);
        assert!((last_y - 180.0).abs() < 1e-4);
    }

    #[test]
    fn rapid_opposite_direction_wheel_reversal_turns_around_immediately() {
        let mut s = SmoothScrollState::new();
        let max_y = 3_000.0;

        // Build strong downward momentum: 3 notches of +120 px = target 360 px.
        for _ in 0..3 {
            s.on_wheel_impulse(120.0);
            let _ = s.absorb_platform_step(s.visual_y, s.visual_y + 120.0, max_y);
            let _ = s.consume_suppressed_scroll_event();
        }
        assert!((s.target_y - 360.0).abs() < 1e-3);

        // Glide a couple of frames down to ~150 px.
        let _ = s.step_frame(1.0);
        let _ = s.step_frame(1.0);
        let mid_y = s.visual_y;
        assert!(mid_y > 100.0 && mid_y < 250.0);

        // User abruptly scrolls UP (-80 px): should reverse immediately from mid_y
        // rather than fighting the leftover downward momentum.
        s.on_wheel_impulse(-120.0);
        let rewind = s.absorb_platform_step(mid_y, mid_y - 80.0, max_y);
        assert_eq!(rewind, Some(mid_y));
        assert!(
            s.target_y < mid_y,
            "target {} must be strictly above current visual_y {} after reversal",
            s.target_y,
            mid_y
        );
        assert!((s.target_y - (mid_y - 80.0)).abs() < 1e-3);

        let next_y = s.step_frame(1.0).expect("should animate upward");
        assert!(
            next_y < mid_y,
            "first frame after reversal must move upward"
        );
    }

    #[test]
    fn scrollbar_drag_cancels_active_glide_immediately() {
        let mut s = SmoothScrollState::new();
        s.scroll_smoothly_to(1_200.0, 2_000.0);
        assert!(s.animating);
        let _ = s.step_frame(1.0);
        assert!(s.animating);

        // External scroll (scrollbar drag or PageDown) cancels active glide and syncs both values.
        s.cancel_on_external_scroll(640.0, 2_000.0);
        assert!(!s.animating);
        assert!(!s.wheel_pending);
        assert_eq!(s.suppress_next_scroll_events, 0);
        assert_eq!(s.visual_y, 640.0);
        assert_eq!(s.target_y, 640.0);
        assert_eq!(s.step_frame(1.0), None);
    }

    #[test]
    fn external_on_scroll_without_wheel_or_suppression_cancels_glide() {
        let mut s = SmoothScrollState::new();
        s.scroll_smoothly_to(1_000.0, 2_000.0);
        assert!(s.animating);
        // No suppressed events queued yet -> an unprompted platform scroll is external!
        assert_eq!(s.absorb_platform_step(0.0, 420.0, 2_000.0), None);
        assert!(!s.animating);
        assert_eq!(s.visual_y, 420.0);
        assert_eq!(s.target_y, 420.0);
    }

    #[test]
    fn high_refresh_120hz_matches_60hz_progress() {
        let mut s60 = SmoothScrollState::new();
        let mut s120 = SmoothScrollState::new();
        s60.scroll_smoothly_to(500.0, 1_000.0);
        s120.scroll_smoothly_to(500.0, 1_000.0);

        let y60 = s60.step_frame(1.0).unwrap();
        let _ = s120.step_frame(0.5).unwrap();
        let y120 = s120.step_frame(0.5).unwrap();

        assert!(
            (y60 - y120).abs() < 1e-3,
            "two 120Hz half-frames ({y120}) must match one 60Hz frame ({y60})"
        );
    }

    #[test]
    fn smooth_zoom_converges_and_clamps_both_editor_and_preview() {
        let mut z = SmoothZoomState::new();
        assert_eq!(z.current_font_pt, DEFAULT_EDITOR_FONT_PT);
        assert_eq!(z.current_preview_pct, DEFAULT_PREVIEW_ZOOM_PCT);
        assert!(!z.animating);

        // Nudge editor zoom smoothly with fractional steps and preview zoom.
        z.nudge_editor_zoom(2.5);
        z.nudge_preview_zoom(50.0);
        assert!(z.animating);
        assert_eq!(z.target_font_pt, 15.5);
        assert_eq!(z.target_preview_pct, 150.0);

        let mut frames = 0;
        let mut prev_font = z.current_font_pt;
        let mut prev_pct = z.current_preview_pct;
        loop {
            let (updated, font, pct) = z.step_frame();
            if !updated {
                break;
            }
            assert!(font >= prev_font);
            assert!(pct >= prev_pct);
            prev_font = font;
            prev_pct = pct;
            frames += 1;
            assert!(frames < 80, "zoom must converge quickly");
        }
        assert!(!z.animating);
        assert!((z.current_font_pt - 15.5).abs() < 1e-4);
        assert!((z.current_preview_pct - 150.0).abs() < 1e-4);

        // Reset editor zoom smoothly back to 13.0 pt.
        z.reset_editor_zoom();
        assert!(z.animating);
        while z.step_frame().0 {}
        assert!((z.current_font_pt - DEFAULT_EDITOR_FONT_PT).abs() < 1e-4);

        // Verify upper and lower clamping bounds.
        z.nudge_editor_zoom(500.0);
        assert_eq!(z.target_font_pt, MAX_EDITOR_FONT_PT);
        z.nudge_editor_zoom(-500.0);
        assert_eq!(z.target_font_pt, MIN_EDITOR_FONT_PT);

        z.set_preview_zoom_target(999.0);
        assert_eq!(z.target_preview_pct, MAX_PREVIEW_ZOOM_PCT);
        z.set_preview_zoom_target(10.0);
        assert_eq!(z.target_preview_pct, MIN_PREVIEW_ZOOM_PCT);
    }

    #[test]
    fn anchored_scroll_preserves_reading_center_point() {
        let viewport_h = 800.0;
        let old_scroll_y = 500.0;
        // Center point in document coordinates is 500 + 400 = 900 px at 100% scale.
        // At 200% scale, that same reading point moves to 1800 px -> scroll_y = 1400 px.
        let zoomed_in =
            SmoothZoomState::compute_anchored_scroll_y(old_scroll_y, 100.0, 200.0, viewport_h);
        assert!((zoomed_in - 1_400.0).abs() < 1e-3);

        // Zooming back 200% -> 100% restores the exact original scroll_y.
        let zoomed_back =
            SmoothZoomState::compute_anchored_scroll_y(zoomed_in, 200.0, 100.0, viewport_h);
        assert!((zoomed_back - old_scroll_y).abs() < 1e-3);

        // Never returns negative scroll offset when zooming out near the top.
        let clamped_top = SmoothZoomState::compute_anchored_scroll_y(0.0, 100.0, 50.0, viewport_h);
        assert_eq!(clamped_top, 0.0);

        // Guards against invalid zero/negative scales.
        assert_eq!(
            compute_anchored_scroll_y(250.0, 0.0, 150.0, viewport_h),
            250.0
        );
    }

    #[test]
    fn independent_editor_and_preview_zoom_tracks_stay_isolated() {
        let mut z = SmoothZoomState::with_initial(13.0, 125.0);

        // Editor-only Ctrl+Wheel nudge must NOT alter preview zoom percentage.
        z.nudge_editor_zoom(2.0);
        while z.step_frame().0 {}
        assert!((z.current_font_pt - 15.0).abs() < 1e-4);
        assert!((z.current_preview_pct - 125.0).abs() < 1e-4);

        // Preview-only Ctrl+Wheel nudge must NOT alter editor font size.
        z.nudge_preview_zoom(25.0);
        while z.step_frame().0 {}
        assert!((z.current_font_pt - 15.0).abs() < 1e-4);
        assert!((z.current_preview_pct - 150.0).abs() < 1e-4);

        // Global Ctrl++ nudges both editor font size and preview zoom together.
        z.nudge_editor_zoom(1.5);
        z.nudge_preview_zoom(15.0);
        while z.step_frame_dt(0.5).0 {}
        assert!((z.current_font_pt - 16.5).abs() < 1e-4);
        assert!((z.current_preview_pct - 165.0).abs() < 1e-4);
    }

    #[test]
    fn precision_trackpad_micro_deltas_pass_through_without_rewind_jitter() {
        let mut s = SmoothScrollState::new();
        let max_y = 4_000.0;

        // Simulate 20 frames of 120 Hz OS-smoothed trackpad panning (+3.5 px per frame).
        let mut pos = 0.0_f32;
        for _ in 0..20 {
            let next_pos = pos + 3.5;
            s.on_wheel_impulse(3.5);
            let rewind = s.absorb_platform_step(pos, next_pos, max_y);
            assert_eq!(
                rewind, None,
                "idle precision trackpad micro-deltas must pass through 1:1 without rewinding"
            );
            assert!(!s.animating);
            assert_eq!(s.suppress_next_scroll_events, 0);
            assert!((s.visual_y - next_pos).abs() < 1e-4);
            assert!((s.target_y - next_pos).abs() < 1e-4);
            pos = next_pos;
        }
    }

    #[test]
    fn missing_or_coalesced_echoes_never_drift_counter_or_swallow_external_drags() {
        let mut s = SmoothScrollState::new();
        let max_y = 5_000.0;

        // Start a smooth programmatic jump to 1_200 px, advancing 10 frames WITHOUT receiving
        // intermediate `on_scroll` echoes (simulating frame-coalesced platform reports).
        s.scroll_smoothly_to(1_200.0, max_y);
        let mut prev_y = s.visual_y;
        for _ in 0..10 {
            let next_y = s.step_frame(1.0).expect("glide frame");
            assert!(next_y > prev_y, "glide must remain strictly monotonic");
            prev_y = next_y;
        }
        assert!(
            s.suppress_next_scroll_events <= MAX_PENDING_ECHO_SUPPRESSIONS,
            "suppression counter must stay bounded even when echoes are coalesced, got {}",
            s.suppress_next_scroll_events
        );

        // User suddenly grabs the scrollbar thumb and drags to 3_400 px while `animating == true`
        // AND `suppress_next_scroll_events > 0`! Because 3_400 != last_commanded_y, it must NOT
        // be swallowed as a programmatic echo and must NEVER bounce back to `prev_y`.
        let was_echo = s.on_observed_scroll(3_400.0, max_y);
        assert!(
            !was_echo,
            "divergent user scrollbar drag must not be mistaken for a programmatic echo"
        );
        assert!(!s.animating);
        assert_eq!(s.suppress_next_scroll_events, 0);
        assert_eq!(s.last_commanded_y, None);
        assert_eq!(s.visual_y, 3_400.0);
        assert_eq!(s.target_y, 3_400.0);
        assert_eq!(s.step_frame(1.0), None);
    }

    #[test]
    fn rapid_wheel_bursts_and_boundary_clamping_converge_monotonically_with_zero_overshoot() {
        let mut s = SmoothScrollState::new();
        let max_y = 600.0;

        // Rapid downward wheel burst pushing past max_y (10 notches * 96 px = 960 px > 600 px).
        let mut history = Vec::new();
        for _ in 0..10 {
            s.on_wheel_impulse(120.0);
            let jumped = (s.visual_y + 96.0).min(max_y);
            if let Some(rewind_y) = s.absorb_platform_step(s.visual_y, jumped, max_y) {
                let _ = s.on_observed_scroll(rewind_y, max_y);
            }
            if let Some(step_y) = s.step_frame(0.5) {
                history.push(step_y);
                let _ = s.on_observed_scroll(step_y, max_y);
            }
        }
        while let Some(step_y) = s.step_frame(0.5) {
            history.push(step_y);
            let _ = s.on_observed_scroll(step_y, max_y);
        }

        for pair in history.windows(2) {
            assert!(
                pair[1] >= pair[0] && pair[1] <= max_y,
                "downward burst must advance monotonically within [0, {max_y}]: {} -> {}",
                pair[0],
                pair[1]
            );
        }
        assert!((s.visual_y - max_y).abs() < 1e-4);
        assert_eq!(s.suppress_next_scroll_events, 0);

        // Rapid upward burst back to 0.0 must also be strictly monotonic and clamp cleanly at 0.0.
        let mut up_history = Vec::new();
        for _ in 0..10 {
            s.on_wheel_impulse(-120.0);
            let jumped = (s.visual_y - 96.0).max(0.0);
            if let Some(rewind_y) = s.absorb_platform_step(s.visual_y, jumped, max_y) {
                let _ = s.on_observed_scroll(rewind_y, max_y);
            }
            if let Some(step_y) = s.step_frame(0.5) {
                up_history.push(step_y);
                let _ = s.on_observed_scroll(step_y, max_y);
            }
        }
        while let Some(step_y) = s.step_frame(0.5) {
            up_history.push(step_y);
            let _ = s.on_observed_scroll(step_y, max_y);
        }
        for pair in up_history.windows(2) {
            assert!(
                pair[1] <= pair[0] && pair[1] >= 0.0,
                "upward burst must retreat monotonically within [0, {max_y}]: {} -> {}",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(s.visual_y, 0.0);
        assert_eq!(s.suppress_next_scroll_events, 0);
    }

    #[test]
    fn wheel_delta_to_zoom_notches_scales_proportionally_for_notched_and_high_res_wheels() {
        use nsh_core::WheelDelta;
        use nsh_core::geometry::{point, px};

        // Standard 3-line mouse wheel notch -> exact +/-1.0 notch.
        assert!(
            (wheel_delta_to_zoom_notches(WheelDelta::Lines(point(0.0, -3.0))) - 1.0).abs() < 1e-5
        );
        assert!(
            (wheel_delta_to_zoom_notches(WheelDelta::Lines(point(0.0, 3.0))) + 1.0).abs() < 1e-5
        );
        // High-resolution wheel / precision touchpad pinch (proportional micro-deltas, never slammed).
        let micro = wheel_delta_to_zoom_notches(WheelDelta::Points(point(px(0.0), px(-4.8))));
        assert!(
            (micro - 0.1).abs() < 1e-4,
            "expected 0.1 notch, got {micro}"
        );
        let full_pt = wheel_delta_to_zoom_notches(WheelDelta::Points(point(px(0.0), px(-48.0))));
        assert!((full_pt - 1.0).abs() < 1e-4);
        // Zero / NaN deltas produce 0.0.
        assert_eq!(
            wheel_delta_to_zoom_notches(WheelDelta::Points(point(px(0.0), px(0.0)))),
            0.0
        );
        assert_eq!(
            wheel_delta_to_zoom_notches(WheelDelta::Lines(point(0.0, f32::NAN))),
            0.0
        );
    }

    #[test]
    fn gpu_zoom_translate_y_pins_viewport_center_exactly() {
        let anchor_cy = 4_400.0_f32;
        for scale in [0.5_f32, 0.85, 1.0, 1.15, 1.5, 2.0] {
            let ty = compute_gpu_zoom_translate_y(scale, anchor_cy);
            let mapped = scale * anchor_cy + ty;
            assert!(
                (mapped - anchor_cy).abs() < 1e-3,
                "anchor_cy drifted at scale={scale}: mapped={mapped} vs {anchor_cy}"
            );
        }
        let sp = gpu_zoom_spring();
        let zeta = sp.damping / (2.0 * (sp.stiffness * sp.mass).sqrt());
        assert!(
            (0.95..=1.08).contains(&zeta),
            "zoom spring should be critically damped (zeta={zeta})"
        );
        assert!(
            sp.frame_rate.is_none(),
            "must run at native 120/240Hz refresh rate"
        );
    }
}
