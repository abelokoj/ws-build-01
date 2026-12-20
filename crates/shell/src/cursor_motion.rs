//! Native Rust + NSH smooth cursor and UI motion engine.
//!
//! Covers all four pillars of smooth workbench motion using NSH's compositor-thread animation
//! graph so animations run at native display refresh rate (60 / 120 / 240 Hz) with **zero
//! per-frame Rust callbacks, zero layout reflow, and zero idle CPU**:
//!
//! 1. **Cursor (`CursorTrailRig`):** GPU-bound `AnimatedValue` springs (`head` + `tail`) feeding a
//!    pointer-transparent `canvas(Painter)` overlay directly over `nsh_base::editor()`, producing
//!    a smooth tapered comet trail and soft caret halo during typing and jumps.
//! 2. **Scroll:** Coordinates with [`crate::smooth_motion::SmoothScrollState`] for wheel glides
//!    and smooth programmatic reveals while respecting OS `reduce_motion()` and big-file guards.
//! 3. **Resize (`trigger_panel_resize_animation`):** Fires NSH's native `animate_layout`
//!    (`LayoutAnimation`) when toggling or resizing side panels, split previews, and bottom drawers.
//! 4. **Open / Close (`modal_enter_motion`):** Binds a crisp GPU `Motion` (`Opacity`, `Scale`,
//!    `TranslateY`) to floating modals and overlays.

#![forbid(unsafe_code)]

use std::fmt;
use std::str::FromStr;

use nsh_base::{Editor, EditorApi};
use nsh_core::animation::{Keyframe, KeyframeTiming, MotionChannel, MotionSpec};
use nsh_core::canvas::LineCap;
use nsh_core::prelude::*;
use nsh_core::{LayoutAnimation, LayoutCurve, LayoutProperty, LayoutTransition};
use serde::{Deserialize, Serialize};

/// Critically damped spring response (ms) for the leading edge of the animated cursor trail.
/// Fast enough that rapid typing never feels laggy while still gliding smoothly between columns.
pub const CURSOR_HEAD_SPRING_MS: f32 = 58.0;

/// Critically damped spring response (ms) for the trailing edge of the animated cursor trail.
/// The delta between head and tail response creates the signature liquid comet trail.
pub const CURSOR_TAIL_SPRING_MS: f32 = 135.0;

/// Faster tail response (ms) used for short single-character typing steps so the trail stays
/// tight and unobtrusive while typing at high WPM.
pub const CURSOR_TYPING_TAIL_SPRING_MS: f32 = 96.0;

/// Peak opacity for the cursor trail during short single-character typing steps.
pub const CURSOR_TYPING_TRAIL_ALPHA: f32 = 0.42;

/// Peak opacity for the cursor trail during larger cursor jumps (Go to Line, Flash Jump, click).
pub const CURSOR_JUMP_TRAIL_ALPHA: f32 = 0.68;

/// Peak opacity for the soft leading caret focus halo during typing and jumps.
pub const CURSOR_HALO_ALPHA: f32 = 0.22;

/// Fade-out duration (ms) for typing-step cursor trails before returning to 0% idle opacity.
pub const CURSOR_TYPING_FADE_MS: f32 = 140.0;

/// Fade-out duration (ms) for longer jump-sweep trails before returning to 0% idle opacity.
pub const CURSOR_JUMP_FADE_MS: f32 = 195.0;

/// Minimum Euclidean movement (logical points) required to trigger a cursor animation, filtering
/// sub-pixel layout jitter.
pub const CURSOR_MIN_MOVE_PX: f32 = 1.5;

/// Distance threshold (logical points) above which a cursor move is treated as a jump sweep
/// rather than a typing step.
pub const CURSOR_JUMP_THRESHOLD_PX: f32 = 42.0;

/// Maximum visual trail span (logical points) allowed for extreme jumps (e.g. jumping hundreds of
/// lines); origins farther away are clamped along the direction vector so the sweep stays crisp.
pub const CURSOR_MAX_TRAIL_SPAN_PX: f32 = 520.0;

/// Default duration (ms) for smooth side-panel, split-preview, and bottom-drawer resize transitions.
pub const PANEL_RESIZE_DURATION_MS: f32 = 140.0;

/// Default duration (ms) for floating modal and popup enter animations.
pub const MODAL_ENTER_DURATION_MS: f32 = 145.0;

/// Visual rendering style for the GPU-composited cursor animation overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorMotionStyle {
    /// Liquid tapered comet polygon connecting trailing and leading caret positions + soft halo.
    #[default]
    Comet,
    /// Crisp straight-line path ribbon + leading caret indicator.
    Line,
    /// Minimal soft focus halo gliding smoothly with the caret while typing.
    Glow,
}

impl CursorMotionStyle {
    /// All cursor motion styles in cycle order.
    pub const ALL: [Self; 3] = [Self::Comet, Self::Line, Self::Glow];

    /// Stable lowercase persistence key stored in `UserSettings`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Comet => "comet",
            Self::Line => "line",
            Self::Glow => "glow",
        }
    }

    /// Short display label rendered in Settings pills and status toasts.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Comet => "Comet",
            Self::Line => "Path Line",
            Self::Glow => "Glow Pulse",
        }
    }

    /// Advances to the next cursor motion style in [`Self::ALL`], wrapping around.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Comet => Self::Line,
            Self::Line => Self::Glow,
            Self::Glow => Self::Comet,
        }
    }
}

impl fmt::Display for CursorMotionStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Error returned when parsing an unknown [`CursorMotionStyle`] string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseCursorMotionStyleError {
    invalid: String,
}

impl fmt::Display for ParseCursorMotionStyleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown cursor motion style {:?}", self.invalid)
    }
}

impl std::error::Error for ParseCursorMotionStyleError {}

impl FromStr for CursorMotionStyle {
    type Err = ParseCursorMotionStyleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "comet" | "smear" => Ok(Self::Comet),
            "line" | "path" | "path_line" => Ok(Self::Line),
            "glow" | "pulse" | "halo" => Ok(Self::Glow),
            other => Err(ParseCursorMotionStyleError {
                invalid: other.to_owned(),
            }),
        }
    }
}

/// Toggle mode controlling whether an animation plays or snaps immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionMode {
    /// Animate smoothly via NSH's compositor graph.
    Animated,
    /// Snap immediately with zero motion (user disabled, reduced motion, or big-file guard).
    Instant,
}

impl MotionMode {
    /// Resolves the effective [`MotionMode`] from user preference, big-file guard, and OS
    /// reduced-motion accessibility setting.
    #[must_use]
    pub fn resolve(user_enabled: bool, big_file: bool, os_reduce_motion: bool) -> Self {
        if user_enabled && !big_file && !os_reduce_motion {
            Self::Animated
        } else {
            Self::Instant
        }
    }
}

/// Caret bounding rectangle in editor-local logical points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorRect {
    /// Left coordinate in editor-local logical points.
    pub x: f32,
    /// Top coordinate in editor-local logical points.
    pub y: f32,
    /// Caret thickness in logical points.
    pub width: f32,
    /// Line/caret height in logical points.
    pub height: f32,
}

impl CursorRect {
    /// Constructs a validated [`CursorRect`], returning `None` if any coordinate is non-finite or
    /// the caret height is non-positive.
    #[must_use]
    pub fn try_new(x: f32, y: f32, width: f32, height: f32) -> Option<Self> {
        if !x.is_finite()
            || !y.is_finite()
            || !width.is_finite()
            || !height.is_finite()
            || height <= 0.5
        {
            return None;
        }
        Some(Self {
            x,
            y,
            width: width.max(1.5),
            height,
        })
    }
}

/// Classification of a caret displacement for selecting snappy typing vs vivid jump physics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CursorMoveKind {
    /// Short movement during typing, backspace, or single-character arrow navigation.
    TypingStep,
    /// Longer movement across lines, words, Flash Jump, Go to Line, or mouse clicks.
    JumpSweep,
}

/// Computed spring physics and fade envelope for a single caret movement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorMoveMetrics {
    /// Whether this displacement is a typing step or a longer jump sweep.
    pub kind: CursorMoveKind,
    /// Euclidean travel distance in logical points.
    pub distance_px: f32,
    /// Effective clamped origin `(x, y)` for the trailing edge so extreme jumps stay crisp.
    pub clamped_origin: (f32, f32),
    /// Peak opacity for the trail ribbon.
    pub trail_alpha: f32,
    /// Peak opacity for the leading caret halo.
    pub halo_alpha: f32,
    /// Fade-out duration in milliseconds.
    pub fade_ms: f32,
    /// Critically damped spring response (ms) for the leading edge.
    pub head_spring_ms: f32,
    /// Critically damped spring response (ms) for the trailing edge.
    pub tail_spring_ms: f32,
}

/// Classifies the caret movement from `prev` to `next` and computes the GPU spring/fade metrics.
///
/// Returns `None` when the displacement is below [`CURSOR_MIN_MOVE_PX`] so sub-pixel jitter never
/// wakes the animation graph.
#[must_use]
pub fn classify_cursor_move(prev: CursorRect, next: CursorRect) -> Option<CursorMoveMetrics> {
    let dx = next.x - prev.x;
    let dy = next.y - prev.y;
    let dist = dx.hypot(dy);
    if !dist.is_finite() || dist < CURSOR_MIN_MOVE_PX {
        return None;
    }

    let clamped_origin = if dist > CURSOR_MAX_TRAIL_SPAN_PX {
        let scale = CURSOR_MAX_TRAIL_SPAN_PX / dist;
        (next.x - dx * scale, next.y - dy * scale)
    } else {
        (prev.x, prev.y)
    };

    let is_jump = dist >= CURSOR_JUMP_THRESHOLD_PX || dy.abs() >= next.height * 0.75;
    let (kind, trail_alpha, fade_ms, tail_spring_ms) = if is_jump {
        (
            CursorMoveKind::JumpSweep,
            CURSOR_JUMP_TRAIL_ALPHA,
            CURSOR_JUMP_FADE_MS,
            CURSOR_TAIL_SPRING_MS,
        )
    } else {
        (
            CursorMoveKind::TypingStep,
            CURSOR_TYPING_TRAIL_ALPHA,
            CURSOR_TYPING_FADE_MS,
            CURSOR_TYPING_TAIL_SPRING_MS,
        )
    };

    Some(CursorMoveMetrics {
        kind,
        distance_px: dist,
        clamped_origin,
        trail_alpha,
        halo_alpha: CURSOR_HALO_ALPHA,
        fade_ms,
        head_spring_ms: CURSOR_HEAD_SPRING_MS,
        tail_spring_ms,
    })
}

/// Builds the snappy [`LayoutAnimation`] used for panel, split, and drawer resizes.
#[must_use]
pub const fn panel_resize_layout_animation() -> LayoutAnimation {
    let mut create = LayoutTransition::new(LayoutCurve::EaseOut, PANEL_RESIZE_DURATION_MS);
    create.property = LayoutProperty::Opacity;
    let update = LayoutTransition::new(LayoutCurve::EaseOut, PANEL_RESIZE_DURATION_MS);
    let mut delete = LayoutTransition::new(LayoutCurve::EaseOut, PANEL_RESIZE_DURATION_MS * 0.85);
    delete.property = LayoutProperty::Opacity;
    LayoutAnimation {
        create: Some(create),
        update: Some(update),
        delete: Some(delete),
    }
}

/// Triggers NSH's native compositor layout animation for panel/drawer open, close, and resize
/// transitions when `mode == MotionMode::Animated`.
pub fn trigger_panel_resize_animation(mode: MotionMode) {
    if mode == MotionMode::Animated {
        animate_layout(panel_resize_layout_animation());
    }
}

/// Builds the crisp GPU [`MotionSpec`] for floating modal/popup entrance
/// (`opacity 0 -> 1`, `scale 0.96 -> 1.0`, `translateY -6 px -> 0 px` over `145 ms`).
#[must_use]
pub fn modal_enter_motion_spec() -> MotionSpec {
    let timing = KeyframeTiming::new(MODAL_ENTER_DURATION_MS).easing(Easing::EaseOut);
    MotionSpec::new(timing)
        .track(
            MotionChannel::Opacity,
            [Keyframe::at(0.0, 0.0), Keyframe::at(1.0, 1.0)],
        )
        .track(
            MotionChannel::Scale,
            [Keyframe::at(0.0, 0.965), Keyframe::at(1.0, 1.0)],
        )
        .track(
            MotionChannel::TranslateY,
            [Keyframe::at(0.0, -6.0), Keyframe::at(1.0, 0.0)],
        )
}

/// Creates a GPU-driven [`Motion`] that immediately plays the crisp modal enter transition when
/// `mode == MotionMode::Animated`, or stays at rest when `MotionMode::Instant`.
#[must_use]
pub fn modal_enter_motion(mode: MotionMode) -> Motion {
    let m = motion();
    if mode == MotionMode::Animated {
        m.entering(modal_enter_motion_spec())
    } else {
        m
    }
}

/// Copyable GPU animation rig driving the cursor trail and soft caret halo on NSH's
/// native compositor thread (zero per-frame Rust callbacks, zero CPU at rest).
#[derive(Clone, Copy)]
pub(crate) struct CursorTrailRig {
    head_x: AnimatedValue,
    head_y: AnimatedValue,
    tail_x: AnimatedValue,
    tail_y: AnimatedValue,
    caret_h: AnimatedValue,
    trail_alpha: AnimatedValue,
    halo_alpha: AnimatedValue,
    last_rect: Signal<Option<CursorRect>>,
}

impl CursorTrailRig {
    /// Allocates the 7 GPU-bound [`AnimatedValue`] nodes once for the lifetime of the editor shell.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            head_x: animated_value(0.0),
            head_y: animated_value(0.0),
            tail_x: animated_value(0.0),
            tail_y: animated_value(0.0),
            caret_h: animated_value(18.0),
            trail_alpha: animated_value(0.0),
            halo_alpha: animated_value(0.0),
            last_rect: signal(None),
        }
    }

    /// Immediately hides any active trail and clears the previous caret anchor (call on tab switch
    /// or external scroll so stale coordinates never sweep across the viewport).
    pub(crate) fn reset(&self) {
        if self.last_rect.get_untracked().is_some() {
            self.trail_alpha.set(0.0);
            self.halo_alpha.set(0.0);
            self.last_rect.set(None);
        }
    }

    /// Samples the live caret bounds from `editor_ref` and drives the GPU spring/fade animation
    /// when `mode == MotionMode::Animated`.
    pub(crate) fn sync_from_editor(&self, editor_ref: ComponentRef<Editor>, mode: MotionMode) {
        let Some(api) = editor_ref.api::<EditorApi>() else {
            return;
        };
        let Some(eb) = api.caret_bounds() else {
            return;
        };
        let Some(next) = CursorRect::try_new(
            eb.bounds.origin.x.0,
            eb.bounds.origin.y.0,
            eb.bounds.size.width.0,
            eb.bounds.size.height.0,
        ) else {
            return;
        };

        let prev_opt = self.last_rect.get_untracked();
        self.last_rect.set(Some(next));

        if mode == MotionMode::Instant {
            self.head_x.set(next.x);
            self.head_y.set(next.y);
            self.tail_x.set(next.x);
            self.tail_y.set(next.y);
            self.caret_h.set(next.height);
            self.trail_alpha.set(0.0);
            self.halo_alpha.set(0.0);
            return;
        }

        let Some(prev) = prev_opt else {
            // First caret observation after mount/tab-switch: anchor silently without flashing.
            self.head_x.set(next.x);
            self.head_y.set(next.y);
            self.tail_x.set(next.x);
            self.tail_y.set(next.y);
            self.caret_h.set(next.height);
            self.trail_alpha.set(0.0);
            self.halo_alpha.set(0.0);
            return;
        };

        let Some(metrics) = classify_cursor_move(prev, next) else {
            return;
        };

        // Clamp very long jumps so the trailing ribbon sweeps cleanly into view rather than
        // streaking from far off-screen.
        if metrics.distance_px > CURSOR_MAX_TRAIL_SPAN_PX {
            self.tail_x.set(metrics.clamped_origin.0);
            self.tail_y.set(metrics.clamped_origin.1);
        }

        let head_spring = Spring::new(metrics.head_spring_ms);
        let tail_spring = Spring::new(metrics.tail_spring_ms);

        let _ = self.head_x.spring(next.x, head_spring);
        let _ = self.head_y.spring(next.y, head_spring);
        let _ = self.tail_x.spring(next.x, tail_spring);
        let _ = self.tail_y.spring(next.y, tail_spring);
        let _ = self.caret_h.spring(next.height, head_spring);

        self.trail_alpha.set(metrics.trail_alpha);
        let _ = self
            .trail_alpha
            .timing(0.0, metrics.fade_ms, Easing::EaseOut);

        self.halo_alpha.set(metrics.halo_alpha);
        let _ = self
            .halo_alpha
            .timing(0.0, metrics.fade_ms * 0.85, Easing::EaseOut);
    }

    /// Renders the pointer-transparent GPU `canvas(Painter)` overlay bound directly to this rig's
    /// [`AnimatedValue`] nodes.
    ///
    /// The painter is rebuilt only when `accent_color` or `style` changes, never per frame and
    /// never per keystroke.
    pub(crate) fn overlay_view(
        self,
        accent_color: impl Fn() -> Hsla + Copy + 'static,
        style_sig: Signal<CursorMotionStyle>,
    ) -> impl IntoElement {
        canvas(move || {
            let color = accent_color();
            let style = style_sig.get();

            let head_right = self.head_x.add(2.5_f32);
            let head_bottom = self.head_y.add(&self.caret_h);
            let half_h = self.caret_h.mul(0.5_f32);
            let head_mid_y = self.head_y.add(&half_h);
            let tail_mid_y = self.tail_y.add(&half_h);
            let tail_inset = self.caret_h.mul(0.22_f32);
            let tail_top = self.tail_y.add(&tail_inset);
            let tail_bottom = self.tail_y.add(&self.caret_h).sub(&tail_inset);
            let halo_x = self.head_x.sub(3.0_f32);
            let halo_y = self.head_y.sub(1.5_f32);
            let halo_h = self.caret_h.add(3.0_f32);

            let base = Painter::new().fill_color(color).stroke_color(color);

            match style {
                CursorMotionStyle::Comet => base
                    // 1. Liquid tapered comet ribbon connecting tail -> head.
                    .global_alpha(&self.trail_alpha)
                    .begin_path()
                    .move_to(&self.tail_x, &tail_top)
                    .line_to(&self.head_x, &self.head_y)
                    .line_to(&head_right, &self.head_y)
                    .line_to(&head_right, &head_bottom)
                    .line_to(&self.head_x, &head_bottom)
                    .line_to(&self.tail_x, &tail_bottom)
                    .close_path()
                    .fill()
                    // 2. Soft leading caret focus halo while moving/typing.
                    .global_alpha(&self.halo_alpha)
                    .fill_rect(&halo_x, &halo_y, 8.5_f32, &halo_h),
                CursorMotionStyle::Line => base
                    // 1. Straight path line between tail and head midpoints.
                    .global_alpha(&self.trail_alpha)
                    .line_width(2.2_f32)
                    .line_cap(LineCap::Round)
                    .begin_path()
                    .move_to(&self.tail_x, &tail_mid_y)
                    .line_to(&self.head_x, &head_mid_y)
                    .stroke()
                    // 2. Crisp leading caret bar.
                    .fill_rect(&self.head_x, &self.head_y, 2.5_f32, &self.caret_h),
                CursorMotionStyle::Glow => base
                    // Subtle soft glow gliding smoothly around the caret.
                    .global_alpha(&self.halo_alpha)
                    .fill_rect(&halo_x, &halo_y, 9.0_f32, &halo_h),
            }
        })
        .test_id("cursor-motion-overlay")
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .pointer_events(PointerEvents::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_motion_style_parses_cycles_and_round_trips() {
        for style in CursorMotionStyle::ALL {
            let parsed: CursorMotionStyle = style
                .as_str()
                .parse()
                .expect("canonical key must parse cleanly");
            assert_eq!(parsed, style);
            assert!(!style.label().is_empty());
        }
        assert_eq!(CursorMotionStyle::Comet.next(), CursorMotionStyle::Line);
        assert_eq!(CursorMotionStyle::Line.next(), CursorMotionStyle::Glow);
        assert_eq!(CursorMotionStyle::Glow.next(), CursorMotionStyle::Comet);
        assert!("smear".parse::<CursorMotionStyle>().is_ok());
        assert!("invalid-style".parse::<CursorMotionStyle>().is_err());
    }

    #[test]
    fn motion_mode_respects_user_toggle_big_file_and_reduce_motion() {
        assert_eq!(
            MotionMode::resolve(true, false, false),
            MotionMode::Animated
        );
        assert_eq!(
            MotionMode::resolve(false, false, false),
            MotionMode::Instant
        );
        assert_eq!(MotionMode::resolve(true, true, false), MotionMode::Instant);
        assert_eq!(MotionMode::resolve(true, false, true), MotionMode::Instant);
    }

    #[test]
    fn cursor_rect_rejects_non_finite_or_zero_height() {
        assert!(CursorRect::try_new(f32::NAN, 10.0, 2.0, 18.0).is_none());
        assert!(CursorRect::try_new(10.0, f32::INFINITY, 2.0, 18.0).is_none());
        assert!(CursorRect::try_new(10.0, 10.0, 2.0, 0.0).is_none());
        let valid = CursorRect::try_new(12.0, 24.0, 0.0, 18.0).expect("valid caret");
        assert!(valid.width >= 1.5);
        assert_eq!(valid.height, 18.0);
    }

    #[test]
    fn classify_cursor_move_distinguishes_jitter_typing_and_jumps() {
        let a = CursorRect::try_new(40.0, 100.0, 2.0, 18.0).expect("a");
        let jitter = CursorRect::try_new(40.5, 100.2, 2.0, 18.0).expect("jitter");
        assert!(
            classify_cursor_move(a, jitter).is_none(),
            "sub-pixel jitter should not wake animation graph"
        );

        let typed = CursorRect::try_new(48.0, 100.0, 2.0, 18.0).expect("typed");
        let step = classify_cursor_move(a, typed).expect("typing step");
        assert_eq!(step.kind, CursorMoveKind::TypingStep);
        assert_eq!(step.trail_alpha, CURSOR_TYPING_TRAIL_ALPHA);
        assert_eq!(step.tail_spring_ms, CURSOR_TYPING_TAIL_SPRING_MS);

        let jumped = CursorRect::try_new(160.0, 280.0, 2.0, 18.0).expect("jumped");
        let sweep = classify_cursor_move(a, jumped).expect("jump sweep");
        assert_eq!(sweep.kind, CursorMoveKind::JumpSweep);
        assert_eq!(sweep.trail_alpha, CURSOR_JUMP_TRAIL_ALPHA);
        assert_eq!(sweep.tail_spring_ms, CURSOR_TAIL_SPRING_MS);
    }

    #[test]
    fn extreme_jumps_clamp_trail_origin_along_direction_vector() {
        let start = CursorRect::try_new(10.0, 0.0, 2.0, 18.0).expect("start");
        let far = CursorRect::try_new(10.0, 2000.0, 2.0, 18.0).expect("far");
        let metrics = classify_cursor_move(start, far).expect("far jump");
        let span = (far.x - metrics.clamped_origin.0).hypot(far.y - metrics.clamped_origin.1);
        assert!(
            (span - CURSOR_MAX_TRAIL_SPAN_PX).abs() < 0.5,
            "expected clamped span ~{CURSOR_MAX_TRAIL_SPAN_PX}, got {span}"
        );
    }

    #[test]
    fn panel_resize_and_modal_enter_specs_are_snappy_and_well_formed() {
        let layout = panel_resize_layout_animation();
        assert_eq!(
            layout.update.expect("update transition").duration_ms,
            PANEL_RESIZE_DURATION_MS
        );
        let modal = modal_enter_motion_spec();
        assert_eq!(modal.timing.duration_ms, MODAL_ENTER_DURATION_MS);
        assert_eq!(modal.tracks.len(), 3);
    }
}
