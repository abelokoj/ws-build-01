//! Native Rust + NSH smooth cursor and UI motion engine.
//!
//! Covers all four pillars of smooth workbench motion using NSH's compositor-thread animation
//! graph so animations run at native display refresh rate (60 / 120 / 240 Hz) with **zero
//! per-frame Rust callbacks, zero layout reflow, and zero idle CPU**:
//!
//! 1. **Cursor (`CursorTrailRig`):** GPU-bound `AnimatedValue` springs and timed particle/ghost
//!    channels feeding a pointer-transparent `canvas(Painter)` overlay directly over
//!    `nsh_base::editor()`, supporting **Off** plus 13 selectable trail styles (**Elastic**,
//!    **Meteor**, **Ember**, **Stardust**, **Afterglow**, **Ripple**, **Ink**, **Laser**,
//!    **Crosshair**, **Pulse**, **Breeze**, **Dust**, and **Tornado**).
//! 2. **Scroll:** Coordinates with [`crate::smooth_motion::SmoothScrollState`] for wheel glides
//!    and smooth programmatic reveals while respecting OS `reduce_motion()` and big-file guards.
//! 3. **Resize (`trigger_panel_resize_animation`):** Fires NSH's native `animate_layout`
//!    (`LayoutAnimation`) when toggling or resizing side panels, split previews, and bottom drawers.
//! 4. **Open / Close (`modal_enter_motion`):** Binds a crisp GPU `Motion` (`Opacity`, `Scale`,
//!    `TranslateY`) to floating modals and overlays.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::f32::consts::TAU;
use std::fmt;
use std::rc::Rc;
use std::str::FromStr;
use std::time::Duration;

use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{Editor, EditorApi, button, theme};
use nsh_core::animation::{Keyframe, KeyframeTiming, MotionChannel, MotionSpec};
use nsh_core::canvas::LineCap;
use nsh_core::element::{AdaptiveColor, BorderCurve, cleanup};
use nsh_core::prelude::*;
use nsh_core::{LayoutAnimation, LayoutCurve, LayoutProperty, LayoutTransition};
use serde::{Deserialize, Serialize};

/// Minimum user-selectable cursor animation speed percentage (`40%` = 2.5x slower duration).
pub const CURSOR_SPEED_PCT_MIN: u16 = 40;

/// Maximum user-selectable cursor animation speed percentage (`200%` = 2x faster duration).
pub const CURSOR_SPEED_PCT_MAX: u16 = 200;

/// Default user-selectable cursor animation speed percentage (`100%` = tuned comfortable pace).
pub const CURSOR_SPEED_PCT_DEFAULT: u16 = 100;

/// Step size in percentage points for Cursor Animation Speed stepper controls.
pub const CURSOR_SPEED_PCT_STEP: u16 = 10;

/// Clamps a cursor animation speed percentage into `[40, 200]`.
#[must_use]
pub const fn clamp_cursor_speed_pct(pct: u16) -> u16 {
    if pct < CURSOR_SPEED_PCT_MIN {
        CURSOR_SPEED_PCT_MIN
    } else if pct > CURSOR_SPEED_PCT_MAX {
        CURSOR_SPEED_PCT_MAX
    } else {
        pct
    }
}

/// Converts a user-configured cursor animation speed percentage (`40..=200`, default `100`) into
/// the corresponding duration multiplier (`100 / speed_pct`).
///
/// Lower speed percentages produce longer springs and fade durations; higher speed percentages
/// make the animations snappier.
#[must_use]
pub fn cursor_duration_scale(speed_pct: u16) -> f32 {
    100.0 / f32::from(clamp_cursor_speed_pct(speed_pct))
}

/// Critically damped spring response (ms) for the leading edge of the animated cursor trail.
/// Tuned 30% slower than the initial baseline so leaps stay clearly readable without feeling laggy.
pub const CURSOR_HEAD_SPRING_MS: f32 = 83.0;

/// Critically damped spring response (ms) for the trailing edge of the animated cursor trail.
/// The delta between head and tail response creates the signature liquid meteor trail.
pub const CURSOR_TAIL_SPRING_MS: f32 = 193.0;

/// Faster tail response (ms) used for short single-character typing steps so the trail stays
/// tight and unobtrusive while typing at high WPM.
pub const CURSOR_TYPING_TAIL_SPRING_MS: f32 = 137.0;

/// Fast spring response (ms) for the leading corners of the elastic four-corner quad.
pub const ELASTIC_LEAD_SPRING_MS: f32 = 71.0;

/// Elastic spring response (ms) for the trailing corners of the four-corner quad on jumps.
pub const ELASTIC_TRAIL_SPRING_MS: f32 = 236.0;

/// Tighter trailing corner spring (ms) for the four-corner quad on single-character typing.
pub const ELASTIC_TYPING_TRAIL_SPRING_MS: f32 = 149.0;

/// Peak opacity for the cursor trail during short single-character typing steps.
pub const CURSOR_TYPING_TRAIL_ALPHA: f32 = 0.42;

/// Peak opacity for the cursor trail during larger cursor jumps (Go to Line, Flash Jump, click).
pub const CURSOR_JUMP_TRAIL_ALPHA: f32 = 0.68;

/// Peak opacity for the soft leading caret focus halo during typing and jumps.
pub const CURSOR_HALO_ALPHA: f32 = 0.22;

/// Fade-out duration (ms) for typing-step cursor trails before returning to 0% idle opacity.
pub const CURSOR_TYPING_FADE_MS: f32 = 200.0;

/// Fade-out duration (ms) for longer jump-sweep trails before returning to 0% idle opacity.
pub const CURSOR_JUMP_FADE_MS: f32 = 279.0;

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

/// Number of shared GPU-animated particle/ghost channels allocated once inside [`CursorTrailRig`].
pub const MAX_TRAIL_PARTICLES: usize = 8;

/// Number of discrete stepped afterimage carets rendered by [`CursorMotionStyle::Afterglow`].
pub const AFTERGLOW_GHOST_COUNT: usize = 5;

/// Visual rendering style for the GPU-composited cursor trail overlay (`Off` + 13 animated styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorMotionStyle {
    /// 0. Disable the cursor trail overlay while preserving optional panel and modal motion.
    Off,
    /// 1. Default: four-corner independent spring quad that stretches elastically on jumps.
    #[default]
    Elastic,
    /// 2. Tapered luminous teardrop tail connecting a trailing spring tail to the leading head.
    Meteor,
    /// 3. Multi-layer thermal flame streak with flickering fire ribbons and rising embers.
    Ember,
    /// 4. Luminous stardust particle burst scattering with gentle gravity along jump vectors.
    Stardust,
    /// 5. Stepped geometric caret afterimages fading out sequentially along the jump path.
    Afterglow,
    /// 6. Expanding concentric sonar focus rings radiating from the landing caret.
    Ripple,
    /// 7. Curved calligraphic fountain-pen brush stroke with subtle ink nib flecks.
    Ink,
    /// 8. Razor-thin glowing sightline beam with bright inner core and landing starburst glint.
    Laser,
    /// 9. Converging horizontal and vertical hairline guides plus closing target-lock brackets.
    Crosshair,
    /// 10. Distraction-free soft radial glow halo gliding smoothly onto the active caret.
    Pulse,
    /// 11. Sweeping aerodynamic wind-gust streamlines and curling air wisps drifting past jumps.
    Breeze,
    /// 12. Soft atmospheric dust puffs billowing gently off takeoff and settling around landing.
    Dust,
    /// 13. Swirling conical spiral vortex funnel with lifted orbiting debris around the caret.
    Tornado,
}

impl CursorMotionStyle {
    /// All 14 selectable cursor trail styles (`Off` + 13 numbered styles) in Settings gallery order.
    pub const ALL: [Self; 14] = [
        Self::Off,
        Self::Elastic,
        Self::Meteor,
        Self::Ember,
        Self::Stardust,
        Self::Afterglow,
        Self::Ripple,
        Self::Ink,
        Self::Laser,
        Self::Crosshair,
        Self::Pulse,
        Self::Breeze,
        Self::Dust,
        Self::Tornado,
    ];

    /// Stable lowercase persistence key stored in `UserSettings`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Elastic => "elastic",
            Self::Meteor => "meteor",
            Self::Ember => "ember",
            Self::Stardust => "stardust",
            Self::Afterglow => "afterglow",
            Self::Ripple => "ripple",
            Self::Ink => "ink",
            Self::Laser => "laser",
            Self::Crosshair => "crosshair",
            Self::Pulse => "pulse",
            Self::Breeze => "breeze",
            Self::Dust => "dust",
            Self::Tornado => "tornado",
        }
    }

    /// Short display label rendered in Settings pills, gallery headers, and status toasts.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Elastic => "Elastic",
            Self::Meteor => "Meteor",
            Self::Ember => "Ember",
            Self::Stardust => "Stardust",
            Self::Afterglow => "Afterglow",
            Self::Ripple => "Ripple",
            Self::Ink => "Ink",
            Self::Laser => "Laser",
            Self::Crosshair => "Crosshair",
            Self::Pulse => "Pulse",
            Self::Breeze => "Breeze",
            Self::Dust => "Dust",
            Self::Tornado => "Tornado",
        }
    }

    /// Concise descriptive subtitle displayed above the Settings gallery for the active style.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Off => "Instant snap with no cursor trail.",
            Self::Elastic => "Four-corner elastic stretch that snaps taut into the landing caret.",
            Self::Meteor => "Smooth tapered luminous tail gliding behind the active caret.",
            Self::Ember => "Fiery thermal streak with flickering ribbons and rising embers.",
            Self::Stardust => "Twinkling starlight particles scattering with gentle gravity.",
            Self::Afterglow => "Stepped geometric afterimages fading sequentially along the path.",
            Self::Ripple => "Expanding concentric sonar focus rings radiating from landing.",
            Self::Ink => "Curved calligraphic fountain-pen stroke with subtle nib flecks.",
            Self::Laser => "Precision glowing sightline beam with a crisp landing starburst.",
            Self::Crosshair => "Converging horizontal/vertical hairline guides and lock brackets.",
            Self::Pulse => "Distraction-free soft radial glow halo gliding smoothly with caret.",
            Self::Breeze => "Sweeping airy wind-gust streamlines and wisps drifting past jumps.",
            Self::Dust => "Soft billowing atmospheric dust puffs diffusing gently in air.",
            Self::Tornado => "Swirling spiral vortex funnel with lifted orbiting wind arcs.",
        }
    }

    /// Compact right-aligned header tagline shown inside each Settings live gallery card.
    #[must_use]
    pub const fn short_tagline(self) -> &'static str {
        match self {
            Self::Off => "Instant snap, no trail",
            Self::Elastic => "4-corner stretching quad",
            Self::Meteor => "Tapered luminous tail",
            Self::Ember => "Flame ribbon & embers",
            Self::Stardust => "Twinkling star particles",
            Self::Afterglow => "Stepped fading ghosts",
            Self::Ripple => "Expanding sonar rings",
            Self::Ink => "Calligraphic quill stroke",
            Self::Laser => "Glowing sightline beam",
            Self::Crosshair => "Target-lock guide lines",
            Self::Pulse => "Soft gliding focus halo",
            Self::Breeze => "Sweeping wind streamlines",
            Self::Dust => "Billowing soft dust puffs",
            Self::Tornado => "Swirling spiral vortex",
        }
    }

    /// Display number badge (`0` for `Off`, `1..=13` for the 13 animated styles).
    #[must_use]
    pub const fn index_number(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Elastic => 1,
            Self::Meteor => 2,
            Self::Ember => 3,
            Self::Stardust => 4,
            Self::Afterglow => 5,
            Self::Ripple => 6,
            Self::Ink => 7,
            Self::Laser => 8,
            Self::Crosshair => 9,
            Self::Pulse => 10,
            Self::Breeze => 11,
            Self::Dust => 12,
            Self::Tornado => 13,
        }
    }

    /// Stable Settings segmented-pill `test_id` for unambiguous E2E targeting.
    #[must_use]
    pub const fn settings_test_id(self) -> &'static str {
        match self {
            Self::Off => "cursor-trail-style-off",
            Self::Elastic => "cursor-trail-style-elastic",
            Self::Meteor => "cursor-trail-style-meteor",
            Self::Ember => "cursor-trail-style-ember",
            Self::Stardust => "cursor-trail-style-stardust",
            Self::Afterglow => "cursor-trail-style-afterglow",
            Self::Ripple => "cursor-trail-style-ripple",
            Self::Ink => "cursor-trail-style-ink",
            Self::Laser => "cursor-trail-style-laser",
            Self::Crosshair => "cursor-trail-style-crosshair",
            Self::Pulse => "cursor-trail-style-pulse",
            Self::Breeze => "cursor-trail-style-breeze",
            Self::Dust => "cursor-trail-style-dust",
            Self::Tornado => "cursor-trail-style-tornado",
        }
    }

    /// Stable Settings live gallery card `test_id` for E2E verification.
    #[must_use]
    pub const fn gallery_card_test_id(self) -> &'static str {
        match self {
            Self::Off => "cursor-trail-card-off",
            Self::Elastic => "cursor-trail-card-elastic",
            Self::Meteor => "cursor-trail-card-meteor",
            Self::Ember => "cursor-trail-card-ember",
            Self::Stardust => "cursor-trail-card-stardust",
            Self::Afterglow => "cursor-trail-card-afterglow",
            Self::Ripple => "cursor-trail-card-ripple",
            Self::Ink => "cursor-trail-card-ink",
            Self::Laser => "cursor-trail-card-laser",
            Self::Crosshair => "cursor-trail-card-crosshair",
            Self::Pulse => "cursor-trail-card-pulse",
            Self::Breeze => "cursor-trail-card-breeze",
            Self::Dust => "cursor-trail-card-dust",
            Self::Tornado => "cursor-trail-card-tornado",
        }
    }

    /// Signature preview accent color used in the Settings 2x7 live gallery.
    #[must_use]
    fn preview_accent_color(self) -> AdaptiveColor {
        match self {
            Self::Off | Self::Elastic => AdaptiveColor {
                light: rgb_hsla(37, 99, 235, 1.0),
                dark: rgb_hsla(96, 165, 250, 1.0),
            },
            Self::Meteor => AdaptiveColor {
                light: rgb_hsla(2, 132, 199, 1.0),
                dark: rgb_hsla(56, 189, 248, 1.0),
            },
            Self::Ember => AdaptiveColor {
                light: rgb_hsla(234, 88, 12, 1.0),
                dark: rgb_hsla(249, 115, 22, 1.0),
            },
            Self::Stardust => AdaptiveColor {
                light: rgb_hsla(217, 119, 6, 1.0),
                dark: rgb_hsla(251, 191, 36, 1.0),
            },
            Self::Afterglow => AdaptiveColor {
                light: rgb_hsla(79, 70, 229, 1.0),
                dark: rgb_hsla(129, 140, 248, 1.0),
            },
            Self::Ripple => AdaptiveColor {
                light: rgb_hsla(13, 148, 136, 1.0),
                dark: rgb_hsla(45, 212, 191, 1.0),
            },
            Self::Ink => AdaptiveColor {
                light: rgb_hsla(67, 56, 202, 1.0),
                dark: rgb_hsla(167, 139, 250, 1.0),
            },
            Self::Laser => AdaptiveColor {
                light: rgb_hsla(225, 29, 72, 1.0),
                dark: rgb_hsla(251, 113, 133, 1.0),
            },
            Self::Crosshair => AdaptiveColor {
                light: rgb_hsla(2, 132, 199, 1.0),
                dark: rgb_hsla(56, 189, 248, 1.0),
            },
            Self::Pulse => AdaptiveColor {
                light: rgb_hsla(124, 58, 237, 1.0),
                dark: rgb_hsla(192, 132, 252, 1.0),
            },
            Self::Breeze => AdaptiveColor {
                light: rgb_hsla(14, 165, 233, 1.0),
                dark: rgb_hsla(125, 211, 252, 1.0),
            },
            Self::Dust => AdaptiveColor {
                light: rgb_hsla(161, 98, 7, 1.0),
                dark: rgb_hsla(214, 184, 138, 1.0),
            },
            Self::Tornado => AdaptiveColor {
                light: rgb_hsla(8, 145, 178, 1.0),
                dark: rgb_hsla(34, 211, 238, 1.0),
            },
        }
    }

    /// Returns `true` when this style renders a visual cursor trail overlay.
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Advances to the next cursor trail style in [`Self::ALL`], wrapping around.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Elastic,
            Self::Elastic => Self::Meteor,
            Self::Meteor => Self::Ember,
            Self::Ember => Self::Stardust,
            Self::Stardust => Self::Afterglow,
            Self::Afterglow => Self::Ripple,
            Self::Ripple => Self::Ink,
            Self::Ink => Self::Laser,
            Self::Laser => Self::Crosshair,
            Self::Crosshair => Self::Pulse,
            Self::Pulse => Self::Breeze,
            Self::Breeze => Self::Dust,
            Self::Dust => Self::Tornado,
            Self::Tornado => Self::Off,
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
            "off" | "none" | "disabled" => Ok(Self::Off),
            "elastic" | "warp" | "stretch" | "railgun" => Ok(Self::Elastic),
            "meteor" | "comet" | "smear" | "line" | "path" | "path_line" => Ok(Self::Meteor),
            "ember" | "blaze" | "fire" | "flame" => Ok(Self::Ember),
            "stardust" | "sparks" | "spark" | "particles" => Ok(Self::Stardust),
            "afterglow" | "echo" | "echoes" | "ghost" | "afterimage" => Ok(Self::Afterglow),
            "ripple" | "sonar" | "ring" => Ok(Self::Ripple),
            "ink" | "quill" | "brush" | "calligraphy" => Ok(Self::Ink),
            "laser" | "beam" | "sightline" => Ok(Self::Laser),
            "crosshair" | "target" | "reticle" => Ok(Self::Crosshair),
            "pulse" | "glow" | "halo" => Ok(Self::Pulse),
            "breeze" | "wind" | "zephyr" | "gust" => Ok(Self::Breeze),
            "dust" | "chalk" | "sand" | "puff" => Ok(Self::Dust),
            "tornado" | "vortex" | "whirlwind" | "spiral" => Ok(Self::Tornado),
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

/// Computes [`CursorMoveMetrics`] scaled by the user's configured cursor animation speed
/// percentage (`40..=200`, default `100`).
#[must_use]
pub fn scaled_cursor_move_metrics(
    prev: CursorRect,
    next: CursorRect,
    speed_pct: u16,
) -> Option<CursorMoveMetrics> {
    let mut metrics = classify_cursor_move(prev, next)?;
    let scale = cursor_duration_scale(speed_pct);
    metrics.fade_ms *= scale;
    metrics.head_spring_ms *= scale;
    metrics.tail_spring_ms *= scale;
    Some(metrics)
}

/// Classifies which of the four caret corners (`[TL, TR, BR, BL]`) lead along the travel vector
/// `(dx, dy)` so [`CursorMotionStyle::Elastic`] applies faster springs to leading corners and
/// elastic stretch springs to trailing corners.
#[must_use]
pub fn elastic_corner_lead_flags(dx: f32, dy: f32, width: f32, height: f32) -> [bool; 4] {
    let dist = dx.hypot(dy);
    if !dist.is_finite() || dist < 1e-4 {
        return [true; 4];
    }
    let nx = dx / dist;
    let ny = dy / dist;
    let hw = width.max(3.6) * 0.5;
    let hh = height.max(8.0) * 0.5;
    let offsets = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
    offsets.map(|(ox, oy)| ox * nx + oy * ny >= 0.0)
}

/// Deterministic zero-dependency pseudo-random scalar in `[-1.0, 1.0]` derived from move geometry
/// and particle slot index so Ember, Stardust, Ink, Breeze, Dust, and Tornado scatter organically
/// without external RNG state.
#[must_use]
fn deterministic_jitter(seed_a: f32, seed_b: f32, slot: usize, salt: u32) -> f32 {
    let mut x = seed_a
        .to_bits()
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(seed_b.to_bits().wrapping_mul(0x85EB_CA6B))
        .wrapping_add((slot as u32).wrapping_mul(0xC2B2_AE35))
        .wrapping_add(salt.wrapping_mul(0x27D4_EB2D));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    let unit = (x & 0x00FF_FFFF) as f32 / 16_777_215.0;
    unit * 2.0 - 1.0
}

/// Converts 8-bit sRGB channels into NSH's [`Hsla`] representation.
#[must_use]
fn rgb_hsla(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: a.clamp(0.0, 1.0),
    }
    .to_hsla()
}

/// Evaluates a point on a quadratic Bezier curve `(p0, ctrl, p1)` at `t in [0.0, 1.0]`.
#[must_use]
fn quad_bezier_point(p0: (f32, f32), ctrl: (f32, f32), p1: (f32, f32), t: f32) -> (f32, f32) {
    let inv = 1.0 - t;
    let x = inv * inv * p0.0 + 2.0 * inv * t * ctrl.0 + t * t * p1.0;
    let y = inv * inv * p0.1 + 2.0 * inv * t * ctrl.1 + t * t * p1.1;
    (x, y)
}

/// Unit-radius vertex offsets `(dx, dy)` for a crisp 5-point classic star (`10` vertices,
/// outer radius `1.0`, inner valley `0.42`, pointing upright).
const FIVE_POINT_STAR_VERTS: [(f32, f32); 10] = [
    (0.0, -1.0),
    (0.246_87, -0.339_79),
    (0.951_06, -0.309_02),
    (0.399_44, 0.129_79),
    (0.587_79, 0.809_02),
    (0.0, 0.42),
    (-0.587_79, 0.809_02),
    (-0.399_44, 0.129_79),
    (-0.951_06, -0.309_02),
    (-0.246_87, -0.339_79),
];

/// Unit-radius vertex offsets `(dx, dy)` for a crisp 4-point sparkle star (`8` vertices,
/// outer points `1.0`, pinched diagonal valleys `0.26`).
const FOUR_POINT_STAR_VERTS: [(f32, f32); 8] = [
    (0.0, -1.0),
    (0.26, -0.26),
    (1.0, 0.0),
    (0.26, 0.26),
    (0.0, 1.0),
    (-0.26, 0.26),
    (-1.0, 0.0),
    (-0.26, -0.26),
];

/// Paints a GPU-animated star polygon scaled by `radius * scale` around `(cx, cy)`.
fn paint_star_polygon(
    mut p: Painter,
    cx: &AnimatedValue,
    cy: &AnimatedValue,
    radius: &AnimatedValue,
    scale: f32,
    verts: &[(f32, f32)],
) -> Painter {
    p = p.begin_path();
    for (idx, &(vx, vy)) in verts.iter().enumerate() {
        let dx = radius.mul(vx * scale);
        let dy = radius.mul(vy * scale);
        let px = cx.add(&dx);
        let py = cy.add(&dy);
        p = if idx == 0 {
            p.move_to(&px, &py)
        } else {
            p.line_to(&px, &py)
        };
    }
    p.close_path().fill()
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

/// Copyable GPU animation rig driving all 13 cursor trail styles on NSH's native compositor
/// thread with zero per-frame Rust callbacks and zero idle CPU.
#[derive(Clone, Copy)]
pub(crate) struct CursorTrailRig {
    head_x: AnimatedValue,
    head_y: AnimatedValue,
    tail_x: AnimatedValue,
    tail_y: AnimatedValue,
    caret_w: AnimatedValue,
    caret_h: AnimatedValue,
    trail_alpha: AnimatedValue,
    halo_alpha: AnimatedValue,
    /// Four independent corner/curve anchors `[0..4]` shared by Elastic, Ink, and Breeze.
    quad_x: [AnimatedValue; 4],
    quad_y: [AnimatedValue; 4],
    /// Eight shared GPU-timed particle/ring/ghost channels.
    slot_x: [AnimatedValue; MAX_TRAIL_PARTICLES],
    slot_y: [AnimatedValue; MAX_TRAIL_PARTICLES],
    slot_r: [AnimatedValue; MAX_TRAIL_PARTICLES],
    slot_a: [AnimatedValue; MAX_TRAIL_PARTICLES],
    last_rect: Signal<Option<CursorRect>>,
}

impl CursorTrailRig {
    /// Allocates all GPU-bound [`AnimatedValue`] nodes once for the lifetime of an editor or
    /// Settings preview surface.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            head_x: animated_value(0.0),
            head_y: animated_value(0.0),
            tail_x: animated_value(0.0),
            tail_y: animated_value(0.0),
            caret_w: animated_value(2.5),
            caret_h: animated_value(18.0),
            trail_alpha: animated_value(0.0),
            halo_alpha: animated_value(0.0),
            quad_x: std::array::from_fn(|_| animated_value(0.0)),
            quad_y: std::array::from_fn(|_| animated_value(0.0)),
            slot_x: std::array::from_fn(|_| animated_value(0.0)),
            slot_y: std::array::from_fn(|_| animated_value(0.0)),
            slot_r: std::array::from_fn(|_| animated_value(0.0)),
            slot_a: std::array::from_fn(|_| animated_value(0.0)),
            last_rect: signal(None),
        }
    }

    /// Immediately hides any active trail and clears the previous caret anchor (call on tab switch
    /// or external scroll so stale coordinates never sweep across the viewport).
    ///
    /// No-ops after the first reset while scrolling so 120 Hz scroll frames trigger zero
    /// `AnimatedValue::set` writes.
    pub(crate) fn reset(&self) {
        if self.last_rect.get_untracked().is_some() {
            self.clear_alphas();
            self.last_rect.set(None);
        }
    }

    fn clear_alphas(&self) {
        self.trail_alpha.set(0.0);
        self.halo_alpha.set(0.0);
        for a in &self.slot_a {
            a.set(0.0);
        }
    }

    fn snap_geometry(&self, rect: CursorRect) {
        let w = rect.width.max(3.6);
        let h = rect.height;
        self.head_x.set(rect.x);
        self.head_y.set(rect.y);
        self.tail_x.set(rect.x);
        self.tail_y.set(rect.y);
        self.caret_w.set(rect.width.max(2.4));
        self.caret_h.set(h);
        let corners = [
            (rect.x, rect.y),
            (rect.x + w, rect.y),
            (rect.x + w, rect.y + h),
            (rect.x, rect.y + h),
        ];
        for (i, (cx, cy)) in corners.into_iter().enumerate() {
            self.quad_x[i].set(cx);
            self.quad_y[i].set(cy);
        }
        self.clear_alphas();
    }

    /// Samples the live caret bounds from `editor_ref` and drives the active GPU trail animation
    /// when `mode == MotionMode::Animated` and `style != CursorMotionStyle::Off`.
    pub(crate) fn sync_from_editor(
        &self,
        editor_ref: ComponentRef<Editor>,
        style: CursorMotionStyle,
        speed_pct: u16,
        mode: MotionMode,
    ) {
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

        if mode == MotionMode::Instant || !style.is_active() {
            self.snap_geometry(next);
            return;
        }

        let Some(prev) = prev_opt else {
            self.snap_geometry(next);
            return;
        };

        self.drive_move(prev, next, style, speed_pct, mode);
    }

    /// Drives the GPU compositor channels for an explicit caret move from `prev` to `next`.
    /// Shared by the live editor overlay and the Settings interactive gallery.
    pub(crate) fn drive_move(
        &self,
        prev: CursorRect,
        next: CursorRect,
        style: CursorMotionStyle,
        speed_pct: u16,
        mode: MotionMode,
    ) {
        self.last_rect.set(Some(next));
        if mode == MotionMode::Instant || !style.is_active() {
            self.snap_geometry(next);
            return;
        }

        let Some(metrics) = scaled_cursor_move_metrics(prev, next, speed_pct) else {
            return;
        };
        let dur_scale = cursor_duration_scale(speed_pct);

        let (ox, oy) = metrics.clamped_origin;
        let dx = next.x - ox;
        let dy = next.y - oy;
        let dist = dx.hypot(dy).max(1.0);
        let is_jump = metrics.kind == CursorMoveKind::JumpSweep;
        let half_w = next.width.max(2.4) * 0.5;
        let half_h = next.height * 0.5;
        let x0 = ox + half_w;
        let y0 = oy + half_h;
        let x1 = next.x + half_w;
        let y1 = next.y + half_h;

        if metrics.distance_px > CURSOR_MAX_TRAIL_SPAN_PX {
            self.tail_x.set(ox);
            self.tail_y.set(oy);
        }

        let head_ms = match style {
            CursorMotionStyle::Laser => 57.0 * dur_scale,
            CursorMotionStyle::Pulse => 109.0 * dur_scale,
            _ => metrics.head_spring_ms,
        };
        let tail_ms = match style {
            CursorMotionStyle::Laser => 150.0 * dur_scale,
            CursorMotionStyle::Crosshair => 171.0 * dur_scale,
            _ => metrics.tail_spring_ms,
        };
        let head_spring = Spring::new(head_ms);
        let tail_spring = Spring::new(tail_ms);

        let _ = self.head_x.spring(next.x, head_spring);
        let _ = self.head_y.spring(next.y, head_spring);
        let _ = self.tail_x.spring(next.x, tail_spring);
        let _ = self.tail_y.spring(next.y, tail_spring);
        let _ = self.caret_w.spring(next.width.max(2.4), head_spring);
        let _ = self.caret_h.spring(next.height, head_spring);

        match style {
            CursorMotionStyle::Off => self.clear_alphas(),
            CursorMotionStyle::Elastic => {
                let w = next.width.max(3.8);
                let h = next.height;
                let prev_corners = [(ox, oy), (ox + w, oy), (ox + w, oy + h), (ox, oy + h)];
                let next_corners = [
                    (next.x, next.y),
                    (next.x + w, next.y),
                    (next.x + w, next.y + h),
                    (next.x, next.y + h),
                ];
                let leads = elastic_corner_lead_flags(dx, dy, w, h);
                let lead_spring = Spring::new(
                    if is_jump {
                        ELASTIC_LEAD_SPRING_MS
                    } else {
                        60.0
                    } * dur_scale,
                );
                let trail_spring = Spring::new(
                    if is_jump {
                        ELASTIC_TRAIL_SPRING_MS
                    } else {
                        ELASTIC_TYPING_TRAIL_SPRING_MS
                    } * dur_scale,
                );
                for i in 0..4 {
                    if metrics.distance_px > CURSOR_MAX_TRAIL_SPAN_PX {
                        self.quad_x[i].set(prev_corners[i].0);
                        self.quad_y[i].set(prev_corners[i].1);
                    }
                    let spring = if leads[i] { lead_spring } else { trail_spring };
                    let _ = self.quad_x[i].spring(next_corners[i].0, spring);
                    let _ = self.quad_y[i].spring(next_corners[i].1, spring);
                }
                self.trail_alpha.set(if is_jump { 0.86 } else { 0.54 });
                let _ = self
                    .trail_alpha
                    .timing(0.0, metrics.fade_ms * 1.15, Easing::EaseOut);
                self.halo_alpha.set(metrics.halo_alpha);
                let _ = self
                    .halo_alpha
                    .timing(0.0, metrics.fade_ms * 0.85, Easing::EaseOut);
            }
            CursorMotionStyle::Meteor => {
                self.trail_alpha.set(metrics.trail_alpha);
                let _ = self
                    .trail_alpha
                    .timing(0.0, metrics.fade_ms, Easing::EaseOut);
                self.halo_alpha.set(metrics.halo_alpha);
                let _ = self
                    .halo_alpha
                    .timing(0.0, metrics.fade_ms * 0.85, Easing::EaseOut);
            }
            CursorMotionStyle::Ember => {
                let peak = if is_jump { 0.88 } else { 0.56 };
                let dur_base = metrics.fade_ms * 1.25;
                self.trail_alpha.set(peak);
                let _ = self.trail_alpha.timing(0.0, dur_base, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.45 } else { 0.28 });
                let _ = self.halo_alpha.timing(0.0, dur_base * 0.9, Easing::EaseOut);

                for i in 0..MAX_TRAIL_PARTICLES {
                    let u = (i as f32 + 0.5) / (MAX_TRAIL_PARTICLES as f32);
                    let jx = deterministic_jitter(dx, dy, i, 1);
                    let jy = deterministic_jitter(dx, dy, i, 2);
                    let jr = deterministic_jitter(dx, dy, i, 3);
                    let sx = ox + dx * u + jx * 4.5;
                    let sy = oy + half_h + dy * u + jy * (half_h * 0.65);
                    let rise = if is_jump {
                        16.0 + (jr + 1.0) * 11.0
                    } else {
                        8.0 + (jr + 1.0) * 5.0
                    };
                    let drift_x = jx * 11.0 + dx * 0.05;
                    let dur = dur_base * (0.75 + 0.45 * u);
                    let start_r = if is_jump {
                        2.6 + (jr + 1.0) * 1.65
                    } else {
                        1.8 + (jr + 1.0) * 0.85
                    };

                    self.slot_x[i].set(sx);
                    self.slot_y[i].set(sy);
                    self.slot_r[i].set(start_r);
                    self.slot_a[i].set(peak * (0.65 + 0.35 * u));

                    let _ = self.slot_x[i].timing(sx + drift_x, dur, Easing::EaseOut);
                    let _ = self.slot_y[i].timing(sy - rise, dur, Easing::EaseOut);
                    let _ = self.slot_r[i].timing(0.35, dur, Easing::EaseOut);
                    let _ = self.slot_a[i].timing(0.0, dur, Easing::EaseOut);
                }
            }
            CursorMotionStyle::Stardust => {
                let peak = if is_jump { 0.94 } else { 0.58 };
                let dur_base = metrics.fade_ms * 1.45;
                self.trail_alpha.set(if is_jump { 0.34 } else { 0.20 });
                let _ = self
                    .trail_alpha
                    .timing(0.0, metrics.fade_ms * 0.75, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.38 } else { 0.22 });
                let _ = self
                    .halo_alpha
                    .timing(0.0, dur_base * 0.65, Easing::EaseOut);

                for i in 0..MAX_TRAIL_PARTICLES {
                    let u = (i as f32 + 0.35) / (MAX_TRAIL_PARTICLES as f32);
                    let jx = deterministic_jitter(dx, dy, i, 11);
                    let jy = deterministic_jitter(dx, dy, i, 17);
                    let js = deterministic_jitter(dx, dy, i, 23);
                    let sx = ox + dx * u + jx * 3.5;
                    let sy = oy + half_h + dy * u + jy * (half_h * 0.55);
                    let spread = if is_jump { 24.0 } else { 11.0 };
                    let vx = jx * spread + dx * 0.08;
                    let vy = jy * (spread * 0.65) + if is_jump { 12.0 } else { 5.0 };
                    let dur = dur_base * (0.72 + 0.38 * ((js + 1.0) * 0.5));
                    let start_r = if is_jump {
                        3.4 + (js + 1.0) * 1.35
                    } else {
                        2.3 + (js + 1.0) * 0.75
                    };

                    self.slot_x[i].set(sx);
                    self.slot_y[i].set(sy);
                    self.slot_r[i].set(start_r);
                    self.slot_a[i].set(peak);

                    let _ = self.slot_x[i].timing(sx + vx, dur, Easing::EaseOut);
                    let _ = self.slot_y[i].timing(sy + vy, dur, Easing::EaseOut);
                    let _ = self.slot_r[i].timing(0.55, dur, Easing::EaseOut);
                    let _ = self.slot_a[i].timing(0.0, dur, Easing::EaseOut);
                }
            }
            CursorMotionStyle::Afterglow => {
                let echo_base = if is_jump { 0.78 } else { 0.44 };
                let echo_ms = metrics.fade_ms * 1.35;
                self.trail_alpha.set(0.0);
                self.halo_alpha.set(if is_jump { 0.30 } else { 0.18 });
                let _ = self
                    .halo_alpha
                    .timing(0.0, metrics.fade_ms * 0.85, Easing::EaseOut);

                for i in 0..MAX_TRAIL_PARTICLES {
                    if i < AFTERGLOW_GHOST_COUNT {
                        let u = i as f32 / (AFTERGLOW_GHOST_COUNT as f32);
                        let gx = ox + dx * u;
                        let gy = oy + dy * u;
                        let peak = echo_base * (0.32 + 0.68 * u);
                        let dur = echo_ms * (0.55 + 0.65 * u);
                        self.slot_x[i].set(gx);
                        self.slot_y[i].set(gy);
                        self.slot_r[i].set(next.width.max(2.6));
                        self.slot_a[i].set(peak);
                        let _ = self.slot_a[i].timing(0.0, dur, Easing::EaseOut);
                    } else {
                        self.slot_a[i].set(0.0);
                    }
                }
            }
            CursorMotionStyle::Ripple => {
                let dur = metrics.fade_ms * 1.65;
                self.trail_alpha.set(0.0);
                self.halo_alpha.set(if is_jump { 0.34 } else { 0.20 });
                let _ = self
                    .halo_alpha
                    .timing(0.0, metrics.fade_ms * 0.8, Easing::EaseOut);

                // Ring 0: primary landing sonar ring; Ring 1: wider outer sonar ring; Ring 2: faint takeoff echo.
                let rings: [(f32, f32, f32, f32, f32, f32); 3] = [
                    (
                        x1,
                        y1,
                        3.0,
                        if is_jump { 28.0 } else { 15.0 },
                        if is_jump { 0.82 } else { 0.50 },
                        dur,
                    ),
                    (
                        x1,
                        y1,
                        2.0,
                        if is_jump { 40.0 } else { 22.0 },
                        if is_jump { 0.52 } else { 0.32 },
                        dur * 1.25,
                    ),
                    (
                        x0,
                        y0,
                        2.0,
                        if is_jump { 13.0 } else { 7.0 },
                        if is_jump { 0.34 } else { 0.16 },
                        dur * 0.6,
                    ),
                ];
                for i in 0..MAX_TRAIL_PARTICLES {
                    if let Some(&(rx, ry, r0, r1, peak, rd)) = rings.get(i) {
                        self.slot_x[i].set(rx);
                        self.slot_y[i].set(ry);
                        self.slot_r[i].set(r0);
                        self.slot_a[i].set(peak);
                        let _ = self.slot_r[i].timing(r1, rd, Easing::EaseOut);
                        let _ = self.slot_a[i].timing(0.0, rd, Easing::EaseOut);
                    } else {
                        self.slot_a[i].set(0.0);
                    }
                }
            }
            CursorMotionStyle::Ink => {
                let dur = metrics.fade_ms * 1.45;
                let nx = -dy / dist;
                let ny = dx / dist;
                let bend = (dist * 0.14).min(18.0) * if dx >= 0.0 { -1.0 } else { 1.0 };
                let ctrl = ((x0 + x1) * 0.5 + nx * bend, (y0 + y1) * 0.5 + ny * bend);

                for (i, t) in [0.0_f32, 0.33, 0.67, 1.0].into_iter().enumerate() {
                    let (bx, by) = quad_bezier_point((x0, y0), ctrl, (x1, y1), t);
                    self.quad_x[i].set(bx);
                    self.quad_y[i].set(by);
                }
                self.trail_alpha.set(if is_jump { 0.84 } else { 0.52 });
                let _ = self.trail_alpha.timing(0.0, dur, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.28 } else { 0.16 });
                let _ = self.halo_alpha.timing(0.0, dur * 0.75, Easing::EaseOut);

                // Six subtle fountain-pen ink flecks scattered gently beside the curve.
                for i in 0..MAX_TRAIL_PARTICLES {
                    if i < 6 {
                        let t = 0.18 + (i as f32 / 6.0) * 0.72;
                        let (bx, by) = quad_bezier_point((x0, y0), ctrl, (x1, y1), t);
                        let jx = deterministic_jitter(dx, dy, i, 31) * 7.5;
                        let jy = deterministic_jitter(dx, dy, i, 37) * 7.5;
                        let r0 = if is_jump {
                            1.2 + (deterministic_jitter(dx, dy, i, 41) + 1.0) * 0.85
                        } else {
                            0.9
                        };
                        self.slot_x[i].set(bx + jx);
                        self.slot_y[i].set(by + jy);
                        self.slot_r[i].set(r0);
                        self.slot_a[i].set(if is_jump { 0.65 } else { 0.35 });
                        let _ = self.slot_r[i].timing(0.3, dur, Easing::EaseOut);
                        let _ = self.slot_a[i].timing(0.0, dur, Easing::EaseOut);
                    } else {
                        self.slot_a[i].set(0.0);
                    }
                }
            }
            CursorMotionStyle::Laser => {
                let dur = metrics.fade_ms * 1.05;
                self.trail_alpha.set(if is_jump { 0.92 } else { 0.58 });
                let _ = self.trail_alpha.timing(0.0, dur, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.48 } else { 0.25 });
                let _ = self.halo_alpha.timing(0.0, dur * 0.85, Easing::EaseOut);

                // Slot 0 drives the landing 4-point starburst glint radius.
                self.slot_x[0].set(x1);
                self.slot_y[0].set(y1);
                self.slot_r[0].set(if is_jump { 8.0 } else { 4.2 });
                self.slot_a[0].set(if is_jump { 0.95 } else { 0.55 });
                let _ = self.slot_r[0].timing(0.0, dur, Easing::EaseOut);
                let _ = self.slot_a[0].timing(0.0, dur, Easing::EaseOut);
                for a in &self.slot_a[1..] {
                    a.set(0.0);
                }
            }
            CursorMotionStyle::Crosshair => {
                let dur = metrics.fade_ms * 1.35;
                self.trail_alpha.set(if is_jump { 0.72 } else { 0.38 });
                let _ = self.trail_alpha.timing(0.0, dur, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.30 } else { 0.16 });
                let _ = self.halo_alpha.timing(0.0, dur * 0.8, Easing::EaseOut);

                // Slot 0 animates the closing target-lock bracket offset around the caret.
                self.slot_x[0].set(next.x);
                self.slot_y[0].set(next.y);
                self.slot_r[0].set(if is_jump { 16.0 } else { 8.0 });
                self.slot_a[0].set(if is_jump { 0.85 } else { 0.45 });
                let _ = self.slot_r[0].timing(3.5, dur * 0.85, Easing::EaseOut);
                let _ = self.slot_a[0].timing(0.0, dur, Easing::EaseOut);
                for a in &self.slot_a[1..] {
                    a.set(0.0);
                }
            }
            CursorMotionStyle::Pulse => {
                let dur = metrics.fade_ms * 1.5;
                self.trail_alpha.set(0.0);
                self.halo_alpha.set(if is_jump { 0.44 } else { 0.28 });
                let _ = self.halo_alpha.timing(0.0, dur, Easing::EaseOut);

                // Two soft concentric focus halos gliding smoothly with the caret.
                self.slot_x[0].set(x1);
                self.slot_y[0].set(y1);
                self.slot_r[0].set(if is_jump { 9.0 } else { 6.0 });
                self.slot_a[0].set(if is_jump { 0.34 } else { 0.22 });
                let _ =
                    self.slot_r[0].timing(if is_jump { 22.0 } else { 14.0 }, dur, Easing::EaseOut);
                let _ = self.slot_a[0].timing(0.0, dur, Easing::EaseOut);

                self.slot_x[1].set(x1);
                self.slot_y[1].set(y1);
                self.slot_r[1].set(5.5);
                self.slot_a[1].set(if is_jump { 0.52 } else { 0.34 });
                let _ = self.slot_r[1].timing(13.0, dur * 0.9, Easing::EaseOut);
                let _ = self.slot_a[1].timing(0.0, dur * 0.9, Easing::EaseOut);

                for a in &self.slot_a[2..] {
                    a.set(0.0);
                }
            }
            CursorMotionStyle::Breeze => {
                let dur = metrics.fade_ms * 1.55;
                let ux = dx / dist;
                let uy = dy / dist;
                let nx = -uy;
                let ny = ux;
                let drift = if is_jump { 24.0 } else { 11.0 };

                // Main curved wind gust streamline undulating gently and drifting forward.
                let wave_offsets = [0.0_f32, 6.5, -5.5, 2.5];
                for (i, t) in [0.0_f32, 0.33, 0.67, 1.0].into_iter().enumerate() {
                    let sx = x0 + dx * t + nx * wave_offsets[i];
                    let sy = y0 + dy * t + ny * wave_offsets[i];
                    self.quad_x[i].set(sx);
                    self.quad_y[i].set(sy);
                    let _ = self.quad_x[i].timing(sx + ux * drift, dur, Easing::EaseOut);
                    let _ = self.quad_y[i].timing(sy + uy * drift, dur, Easing::EaseOut);
                }

                self.trail_alpha.set(if is_jump { 0.78 } else { 0.45 });
                let _ = self.trail_alpha.timing(0.0, dur, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.24 } else { 0.14 });
                let _ = self.halo_alpha.timing(0.0, dur * 0.8, Easing::EaseOut);

                // Six drifting airy wind wisps streaming past the jump path.
                for i in 0..MAX_TRAIL_PARTICLES {
                    if i < 6 {
                        let u = (i as f32 + 0.3) / 6.0;
                        let lane = if i % 2 == 0 { 1.0 } else { -1.0 };
                        let off = lane * (5.0 + (i as f32) * 1.6);
                        let sx = x0 + dx * u + nx * off;
                        let sy = y0 + dy * u + ny * off;
                        let wisp_drift = drift * (0.85 + 0.45 * u);
                        self.slot_x[i].set(sx);
                        self.slot_y[i].set(sy);
                        self.slot_r[i].set(if is_jump { 9.0 } else { 5.0 });
                        self.slot_a[i].set(if is_jump { 0.62 } else { 0.34 });
                        let _ = self.slot_x[i].timing(
                            sx + ux * wisp_drift,
                            dur * (0.8 + 0.3 * u),
                            Easing::EaseOut,
                        );
                        let _ = self.slot_y[i].timing(
                            sy + uy * wisp_drift + lane * 3.5,
                            dur * (0.8 + 0.3 * u),
                            Easing::EaseOut,
                        );
                        let _ = self.slot_a[i].timing(0.0, dur * (0.8 + 0.3 * u), Easing::EaseOut);
                    } else {
                        self.slot_a[i].set(0.0);
                    }
                }
            }
            CursorMotionStyle::Dust => {
                // Soft atmospheric dust puffs that EXPAND and gently diffuse in air currents.
                let dur_base = metrics.fade_ms * 1.8;
                self.trail_alpha.set(0.0);
                self.halo_alpha.set(if is_jump { 0.24 } else { 0.14 });
                let _ = self
                    .halo_alpha
                    .timing(0.0, metrics.fade_ms * 0.9, Easing::EaseOut);

                for i in 0..MAX_TRAIL_PARTICLES {
                    // Cluster puffs at takeoff, along flight, and around landing.
                    let u = match i {
                        0 => 0.04,
                        1 => 0.14,
                        2 => 0.32,
                        3 => 0.50,
                        4 => 0.68,
                        5 => 0.84,
                        6 => 0.95,
                        _ => 1.0,
                    };
                    let jx = deterministic_jitter(dx, dy, i, 53);
                    let jy = deterministic_jitter(dx, dy, i, 59);
                    let jr = deterministic_jitter(dx, dy, i, 61);
                    let sx = x0 + dx * u + jx * 5.0;
                    let sy = y0 + dy * u + jy * 5.5;
                    let spread = if is_jump { 14.0 } else { 6.5 };
                    let r0 = if is_jump {
                        2.2 + (jr + 1.0) * 1.2
                    } else {
                        1.6 + (jr + 1.0) * 0.6
                    };
                    let r_end = if is_jump {
                        8.5 + (jr + 1.0) * 3.2
                    } else {
                        4.8 + (jr + 1.0) * 1.6
                    };
                    let dur = dur_base * (0.78 + 0.36 * ((jr + 1.0) * 0.5));

                    self.slot_x[i].set(sx);
                    self.slot_y[i].set(sy);
                    self.slot_r[i].set(r0);
                    self.slot_a[i].set(if is_jump { 0.42 } else { 0.26 });

                    let _ =
                        self.slot_x[i].timing(sx + jx * spread + dx * 0.05, dur, Easing::EaseOut);
                    let _ =
                        self.slot_y[i].timing(sy + jy * (spread * 0.6) - 6.5, dur, Easing::EaseOut);
                    let _ = self.slot_r[i].timing(r_end, dur, Easing::EaseOut);
                    let _ = self.slot_a[i].timing(0.0, dur, Easing::EaseOut);
                }
            }
            CursorMotionStyle::Tornado => {
                // Swirling conical vortex funnel traveling into the landing caret with counter-sweeping
                // funnel rings and ascending debris motes.
                let dur = metrics.fade_ms * 1.7;
                self.trail_alpha.set(if is_jump { 0.76 } else { 0.44 });
                let _ = self.trail_alpha.timing(0.0, dur, Easing::EaseOut);
                self.halo_alpha.set(if is_jump { 0.34 } else { 0.20 });
                let _ = self.halo_alpha.timing(0.0, dur * 0.85, Easing::EaseOut);

                // Four ascending conical funnel rings (bottom narrow tip -> wide funnel mouth)
                // plus four orbiting debris motes sweeping across the vortex column.
                for i in 0..MAX_TRAIL_PARTICLES {
                    let tier = (i % 4) as f32 / 3.0; // 0.0 bottom tip .. 1.0 wide top
                    let cone_rad = (3.5 + tier * 13.5) * if is_jump { 1.0 } else { 0.65 };
                    let y_start = y1 + half_h - tier * (next.height + 8.0);
                    let dir_sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                    let sx = if i < 4 {
                        x0 + (x1 - x0) * 0.35 - dir_sign * cone_rad
                    } else {
                        x1 - dir_sign * cone_rad
                    };
                    let ex = x1 + dir_sign * cone_rad;
                    let lift = if is_jump { 7.0 + tier * 7.0 } else { 3.5 };
                    let slot_dur = dur * (0.72 + 0.35 * tier);

                    self.slot_x[i].set(sx);
                    self.slot_y[i].set(y_start);
                    self.slot_r[i].set(if i < 4 {
                        cone_rad * 0.72
                    } else {
                        1.4 + tier * 0.9
                    });
                    self.slot_a[i].set(if is_jump { 0.48 + tier * 0.34 } else { 0.32 });

                    let _ = self.slot_x[i].timing(ex, slot_dur, Easing::EaseOut);
                    let _ = self.slot_y[i].timing(y_start - lift, slot_dur, Easing::EaseOut);
                    let _ = self.slot_a[i].timing(0.0, slot_dur, Easing::EaseOut);
                }
            }
        }
    }

    /// Renders the pointer-transparent GPU `canvas(Painter)` overlay bound directly to this rig's
    /// [`AnimatedValue`] nodes with the default `"cursor-motion-overlay"` test ID.
    ///
    /// The painter is rebuilt only when `accent_color` or `style` changes, never per frame and
    /// never per keystroke.
    pub(crate) fn overlay_view(
        self,
        accent_color: impl Fn() -> Hsla + Copy + 'static,
        style_sig: Signal<CursorMotionStyle>,
    ) -> impl IntoElement {
        self.overlay_view_with_id("cursor-motion-overlay", accent_color, style_sig)
    }

    /// Renders the pointer-transparent GPU `canvas(Painter)` overlay with a custom `test_id`.
    pub(crate) fn overlay_view_with_id(
        self,
        test_id: &'static str,
        accent_color: impl Fn() -> Hsla + Copy + 'static,
        style_sig: Signal<CursorMotionStyle>,
    ) -> impl IntoElement {
        canvas(move || {
            let color = accent_color();
            let style = style_sig.get();

            let head_right = self.head_x.add(&self.caret_w);
            let head_bottom = self.head_y.add(&self.caret_h);
            let half_h = self.caret_h.mul(0.5_f32);
            let half_w = self.caret_w.mul(0.5_f32);
            let head_mid_x = self.head_x.add(&half_w);
            let head_mid_y = self.head_y.add(&half_h);
            let tail_mid_x = self.tail_x.add(&half_w);
            let tail_mid_y = self.tail_y.add(&half_h);
            let tail_inset = self.caret_h.mul(0.24_f32);
            let tail_top = self.tail_y.add(&tail_inset);
            let tail_bottom = self.tail_y.add(&self.caret_h).sub(&tail_inset);
            let halo_x = self.head_x.sub(3.0_f32);
            let halo_y = self.head_y.sub(1.5_f32);
            let halo_w = self.caret_w.add(6.0_f32);
            let halo_h = self.caret_h.add(3.0_f32);

            let base = Painter::new().fill_color(color).stroke_color(color);

            match style {
                CursorMotionStyle::Off => Painter::new(),
                CursorMotionStyle::Elastic => base
                    .global_alpha(&self.trail_alpha)
                    .begin_path()
                    .move_to(&self.quad_x[0], &self.quad_y[0])
                    .line_to(&self.quad_x[1], &self.quad_y[1])
                    .line_to(&self.quad_x[2], &self.quad_y[2])
                    .line_to(&self.quad_x[3], &self.quad_y[3])
                    .close_path()
                    .fill()
                    .global_alpha(&self.halo_alpha)
                    .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h),
                CursorMotionStyle::Meteor => base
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
                    .line_width(2.0_f32)
                    .line_cap(LineCap::Round)
                    .begin_path()
                    .move_to(&self.tail_x, &tail_mid_y)
                    .line_to(&self.head_x, &head_mid_y)
                    .stroke()
                    .global_alpha(&self.halo_alpha)
                    .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h),
                CursorMotionStyle::Ember => {
                    let crimson = rgb_hsla(220, 38, 38, 1.0);
                    let orange = rgb_hsla(249, 115, 22, 1.0);
                    let gold = rgb_hsla(251, 191, 36, 1.0);
                    let white_hot = rgb_hsla(255, 250, 220, 1.0);
                    let ember_colors = [
                        crimson, orange, orange, gold, gold, white_hot, gold, white_hot,
                    ];

                    let mut p = Painter::new()
                        .line_cap(LineCap::Round)
                        .global_alpha(&self.trail_alpha)
                        .stroke_color(crimson)
                        .line_width(8.5_f32)
                        .begin_path()
                        .move_to(&self.tail_x, &tail_mid_y)
                        .line_to(&self.head_x, &head_mid_y)
                        .stroke()
                        .stroke_color(orange)
                        .line_width(5.0_f32)
                        .begin_path()
                        .move_to(&self.tail_x, &tail_mid_y)
                        .line_to(&self.head_x, &head_mid_y)
                        .stroke()
                        .stroke_color(gold)
                        .line_width(2.2_f32)
                        .begin_path()
                        .move_to(&self.tail_x, &tail_mid_y)
                        .line_to(&self.head_x, &head_mid_y)
                        .stroke();

                    for (i, ember_col) in ember_colors.into_iter().enumerate() {
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .fill_color(ember_col)
                            .begin_path()
                            .arc(
                                &self.slot_x[i],
                                &self.slot_y[i],
                                &self.slot_r[i],
                                0.0_f32,
                                TAU,
                            )
                            .fill();
                    }

                    p.global_alpha(&self.halo_alpha)
                        .fill_color(orange)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Stardust => {
                    let gold = rgb_hsla(251, 191, 36, 1.0);
                    let amber = rgb_hsla(245, 158, 11, 1.0);
                    let cyan = rgb_hsla(56, 189, 248, 1.0);
                    let glint = rgb_hsla(255, 255, 255, 0.95);

                    let mut p = Painter::new()
                        .line_cap(LineCap::Round)
                        .global_alpha(&self.trail_alpha)
                        .stroke_color(gold)
                        .line_width(1.2_f32)
                        .begin_path()
                        .move_to(&self.tail_x, &tail_mid_y)
                        .line_to(&self.head_x, &head_mid_y)
                        .stroke();

                    for i in 0..MAX_TRAIL_PARTICLES {
                        let star_col = match i % 3 {
                            0 => gold,
                            1 => amber,
                            _ => cyan,
                        };
                        let verts: &[(f32, f32)] = if i % 2 == 0 {
                            &FIVE_POINT_STAR_VERTS
                        } else {
                            &FOUR_POINT_STAR_VERTS
                        };
                        p = p.global_alpha(&self.slot_a[i]).fill_color(star_col);
                        p = paint_star_polygon(
                            p,
                            &self.slot_x[i],
                            &self.slot_y[i],
                            &self.slot_r[i],
                            1.0,
                            verts,
                        );
                        p = p.fill_color(glint);
                        p = paint_star_polygon(
                            p,
                            &self.slot_x[i],
                            &self.slot_y[i],
                            &self.slot_r[i],
                            0.46,
                            verts,
                        );
                    }

                    p.global_alpha(&self.halo_alpha)
                        .fill_color(gold)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Afterglow => {
                    let mut p = Painter::new().fill_color(color);
                    for i in 0..AFTERGLOW_GHOST_COUNT {
                        p = p.global_alpha(&self.slot_a[i]).fill_rect(
                            &self.slot_x[i],
                            &self.slot_y[i],
                            &self.slot_r[i],
                            &self.caret_h,
                        );
                    }
                    p.global_alpha(&self.halo_alpha)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Ripple => {
                    let ring_tint = rgb_hsla(45, 212, 191, 1.0);
                    let ring_fill = rgb_hsla(45, 212, 191, 0.18);
                    let mut p = Painter::new()
                        .stroke_color(ring_tint)
                        .fill_color(ring_fill)
                        .global_alpha(&self.slot_a[0])
                        .begin_path()
                        .arc(
                            &self.slot_x[0],
                            &self.slot_y[0],
                            &self.slot_r[0],
                            0.0_f32,
                            TAU,
                        )
                        .fill()
                        .line_width(2.0_f32)
                        .stroke();

                    for (i, width) in [(1usize, 1.35_f32), (2usize, 1.0_f32)] {
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .line_width(width)
                            .begin_path()
                            .arc(
                                &self.slot_x[i],
                                &self.slot_y[i],
                                &self.slot_r[i],
                                0.0_f32,
                                TAU,
                            )
                            .stroke();
                    }
                    p.global_alpha(&self.halo_alpha)
                        .fill_color(ring_tint)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Ink => {
                    let ink_col = rgb_hsla(129, 108, 240, 1.0);
                    let mut p = Painter::new()
                        .stroke_color(ink_col)
                        .fill_color(ink_col)
                        .line_cap(LineCap::Round)
                        .global_alpha(&self.trail_alpha)
                        // Outer tapered calligraphic stroke path.
                        .line_width(2.3_f32)
                        .begin_path()
                        .move_to(&self.quad_x[0], &self.quad_y[0])
                        .line_to(&self.quad_x[1], &self.quad_y[1])
                        .line_to(&self.quad_x[2], &self.quad_y[2])
                        .line_to(&self.quad_x[3], &self.quad_y[3])
                        .stroke()
                        // Fountain-pen nib swell along mid-stroke.
                        .line_width(5.2_f32)
                        .begin_path()
                        .move_to(&self.quad_x[1], &self.quad_y[1])
                        .line_to(&self.quad_x[2], &self.quad_y[2])
                        .stroke();

                    for i in 0..6 {
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .begin_path()
                            .arc(
                                &self.slot_x[i],
                                &self.slot_y[i],
                                &self.slot_r[i],
                                0.0_f32,
                                TAU,
                            )
                            .fill();
                    }
                    p.global_alpha(&self.halo_alpha)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Laser => {
                    let laser_glow = rgb_hsla(244, 63, 94, 0.42);
                    let laser_beam = rgb_hsla(251, 113, 133, 1.0);
                    let laser_core = rgb_hsla(255, 241, 242, 0.96);

                    let gx_l = self.slot_x[0].sub(&self.slot_r[0]);
                    let gx_r = self.slot_x[0].add(&self.slot_r[0]);
                    let gy_t = self.slot_y[0].sub(&self.slot_r[0]);
                    let gy_b = self.slot_y[0].add(&self.slot_r[0]);

                    Painter::new()
                        .line_cap(LineCap::Round)
                        .global_alpha(&self.trail_alpha)
                        .stroke_color(laser_glow)
                        .line_width(6.2_f32)
                        .begin_path()
                        .move_to(&tail_mid_x, &tail_mid_y)
                        .line_to(&head_mid_x, &head_mid_y)
                        .stroke()
                        .stroke_color(laser_beam)
                        .line_width(2.0_f32)
                        .begin_path()
                        .move_to(&tail_mid_x, &tail_mid_y)
                        .line_to(&head_mid_x, &head_mid_y)
                        .stroke()
                        .stroke_color(laser_core)
                        .line_width(0.85_f32)
                        .begin_path()
                        .move_to(&tail_mid_x, &tail_mid_y)
                        .line_to(&head_mid_x, &head_mid_y)
                        .stroke()
                        // Crisp 4-point landing starburst glint.
                        .global_alpha(&self.slot_a[0])
                        .stroke_color(laser_beam)
                        .line_width(1.25_f32)
                        .begin_path()
                        .move_to(&gx_l, &self.slot_y[0])
                        .line_to(&gx_r, &self.slot_y[0])
                        .move_to(&self.slot_x[0], &gy_t)
                        .line_to(&self.slot_x[0], &gy_b)
                        .stroke()
                        .global_alpha(&self.halo_alpha)
                        .fill_color(laser_beam)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Crosshair => {
                    let guide_col = rgb_hsla(56, 189, 248, 0.55);
                    let bracket_col = rgb_hsla(56, 189, 248, 1.0);
                    let h_left = tail_mid_x.sub(95.0_f32);
                    let h_right = tail_mid_x.add(95.0_f32);
                    let v_top = tail_mid_y.sub(58.0_f32);
                    let v_bot = tail_mid_y.add(58.0_f32);

                    let pad = &self.slot_r[0];
                    let pad_y = self.slot_r[0].mul(0.65_f32);
                    let bx0 = self.slot_x[0].sub(pad);
                    let by0 = self.slot_y[0].sub(&pad_y);
                    let bx1 = self.slot_x[0].add(&self.caret_w).add(pad);
                    let by1 = self.slot_y[0].add(&self.caret_h).add(&pad_y);
                    let arm = 5.5_f32;
                    let bx0_in = bx0.add(arm);
                    let by0_in = by0.add(arm);
                    let bx1_in = bx1.sub(arm);
                    let by1_in = by1.sub(arm);

                    Painter::new()
                        .global_alpha(&self.trail_alpha)
                        .stroke_color(guide_col)
                        .line_width(1.0_f32)
                        .begin_path()
                        .move_to(&h_left, &tail_mid_y)
                        .line_to(&h_right, &tail_mid_y)
                        .move_to(&tail_mid_x, &v_top)
                        .line_to(&tail_mid_x, &v_bot)
                        .stroke()
                        // Four target-lock corner brackets closing onto caret.
                        .global_alpha(&self.slot_a[0])
                        .stroke_color(bracket_col)
                        .line_width(1.5_f32)
                        .begin_path()
                        .move_to(&bx0, &by0_in)
                        .line_to(&bx0, &by0)
                        .line_to(&bx0_in, &by0)
                        .move_to(&bx1_in, &by0)
                        .line_to(&bx1, &by0)
                        .line_to(&bx1, &by0_in)
                        .move_to(&bx1, &by1_in)
                        .line_to(&bx1, &by1)
                        .line_to(&bx1_in, &by1)
                        .move_to(&bx0_in, &by1)
                        .line_to(&bx0, &by1)
                        .line_to(&bx0, &by1_in)
                        .stroke()
                }
                CursorMotionStyle::Pulse => {
                    let aura = rgb_hsla(192, 132, 252, 0.30);
                    let inner = rgb_hsla(192, 132, 252, 0.45);
                    Painter::new()
                        .global_alpha(&self.slot_a[0])
                        .fill_color(aura)
                        .begin_path()
                        .arc(
                            &self.slot_x[0],
                            &self.slot_y[0],
                            &self.slot_r[0],
                            0.0_f32,
                            TAU,
                        )
                        .fill()
                        .global_alpha(&self.slot_a[1])
                        .fill_color(inner)
                        .begin_path()
                        .arc(
                            &self.slot_x[1],
                            &self.slot_y[1],
                            &self.slot_r[1],
                            0.0_f32,
                            TAU,
                        )
                        .fill()
                        .global_alpha(&self.halo_alpha)
                        .fill_color(color)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Breeze => {
                    let wind_main = rgb_hsla(125, 211, 252, 0.92);
                    let wind_mint = rgb_hsla(94, 234, 212, 0.78);
                    let mut p = Painter::new()
                        .line_cap(LineCap::Round)
                        .global_alpha(&self.trail_alpha)
                        .stroke_color(wind_main)
                        .line_width(1.9_f32)
                        .begin_path()
                        .move_to(&self.quad_x[0], &self.quad_y[0])
                        .line_to(&self.quad_x[1], &self.quad_y[1])
                        .line_to(&self.quad_x[2], &self.quad_y[2])
                        .line_to(&self.quad_x[3], &self.quad_y[3])
                        .stroke();

                    for i in 0..6 {
                        let tail_w_x = self.slot_x[i].sub(&self.slot_r[i]);
                        let wisp_col = if i % 2 == 0 { wind_main } else { wind_mint };
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .stroke_color(wisp_col)
                            .line_width(1.25_f32)
                            .begin_path()
                            .move_to(&tail_w_x, &self.slot_y[i])
                            .line_to(&self.slot_x[i], &self.slot_y[i])
                            .stroke();
                    }

                    p.global_alpha(&self.halo_alpha)
                        .fill_color(wind_main)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Dust => {
                    let sand = rgb_hsla(214, 184, 138, 0.72);
                    let chalk = rgb_hsla(240, 226, 200, 0.62);
                    let mut p = Painter::new();
                    for i in 0..MAX_TRAIL_PARTICLES {
                        let puff_col = if i % 2 == 0 { sand } else { chalk };
                        let inner_r = self.slot_r[i].mul(0.55_f32);
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .fill_color(puff_col)
                            .begin_path()
                            .arc(
                                &self.slot_x[i],
                                &self.slot_y[i],
                                &self.slot_r[i],
                                0.0_f32,
                                TAU,
                            )
                            .fill()
                            .begin_path()
                            .arc(&self.slot_x[i], &self.slot_y[i], &inner_r, 0.0_f32, TAU)
                            .fill();
                    }
                    p.global_alpha(&self.halo_alpha)
                        .fill_color(sand)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
                CursorMotionStyle::Tornado => {
                    let swirl_col = rgb_hsla(34, 211, 238, 0.90);
                    let debris_col = rgb_hsla(203, 213, 225, 0.85);
                    let mut p = Painter::new()
                        .line_cap(LineCap::Round)
                        // Ascending funnel wind arcs widening from narrow base to mouth.
                        .stroke_color(swirl_col);

                    for i in 0..4 {
                        let span_l = self.slot_x[i].sub(&self.slot_r[i]);
                        let span_r = self.slot_x[i].add(&self.slot_r[i]);
                        let arch_y = self.slot_y[i].sub(2.2_f32);
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .line_width(1.8 - (i as f32) * 0.2)
                            .begin_path()
                            .move_to(&span_l, &self.slot_y[i])
                            .line_to(&self.slot_x[i], &arch_y)
                            .line_to(&span_r, &self.slot_y[i])
                            .stroke();
                    }

                    // Four orbiting lifted debris particles spiraling up the funnel.
                    for i in 4..MAX_TRAIL_PARTICLES {
                        p = p
                            .global_alpha(&self.slot_a[i])
                            .fill_color(debris_col)
                            .begin_path()
                            .arc(
                                &self.slot_x[i],
                                &self.slot_y[i],
                                &self.slot_r[i],
                                0.0_f32,
                                TAU,
                            )
                            .fill();
                    }

                    p.global_alpha(&self.halo_alpha)
                        .fill_color(swirl_col)
                        .fill_rect(&halo_x, &halo_y, &halo_w, &halo_h)
                }
            }
        })
        .test_id(test_id)
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .pointer_events(PointerEvents::None)
    }
}

/// Six choreographed sample caret stops (`(row_index, CursorRect)`) inside each card of the
/// Settings 2x7 live cursor trail gallery, exercising horizontal, vertical, and diagonal leaps.
const GALLERY_WAYPOINTS: [(usize, CursorRect); 6] = [
    (
        0,
        CursorRect {
            x: 54.0,
            y: 9.0,
            width: 6.5,
            height: 15.0,
        },
    ),
    (
        3,
        CursorRect {
            x: 174.0,
            y: 63.0,
            width: 6.5,
            height: 15.0,
        },
    ),
    (
        1,
        CursorRect {
            x: 160.0,
            y: 27.0,
            width: 6.5,
            height: 15.0,
        },
    ),
    (
        4,
        CursorRect {
            x: 50.0,
            y: 81.0,
            width: 6.5,
            height: 15.0,
        },
    ),
    (
        2,
        CursorRect {
            x: 146.0,
            y: 45.0,
            width: 6.5,
            height: 15.0,
        },
    ),
    (
        0,
        CursorRect {
            x: 182.0,
            y: 9.0,
            width: 6.5,
            height: 15.0,
        },
    ),
];

/// Syntax-highlighted sample token kind used inside each mini-editor gallery card.
#[derive(Clone, Copy)]
enum PreviewTokenKind {
    Keyword,
    Function,
    Number,
    String,
    Operator,
    Comment,
    Plain,
}

impl PreviewTokenKind {
    #[must_use]
    fn color(self) -> AdaptiveColor {
        match self {
            Self::Keyword => AdaptiveColor {
                light: rgb_hsla(124, 58, 237, 1.0),
                dark: rgb_hsla(192, 132, 252, 1.0),
            },
            Self::Function => AdaptiveColor {
                light: rgb_hsla(3, 105, 161, 1.0),
                dark: rgb_hsla(96, 165, 250, 1.0),
            },
            Self::Number => AdaptiveColor {
                light: rgb_hsla(194, 65, 12, 1.0),
                dark: rgb_hsla(251, 146, 60, 1.0),
            },
            Self::String => AdaptiveColor {
                light: rgb_hsla(15, 118, 110, 1.0),
                dark: rgb_hsla(52, 211, 153, 1.0),
            },
            Self::Operator => AdaptiveColor {
                light: rgb_hsla(180, 83, 9, 1.0),
                dark: rgb_hsla(251, 191, 36, 1.0),
            },
            Self::Comment => AdaptiveColor {
                light: rgb_hsla(120, 134, 154, 1.0),
                dark: rgb_hsla(100, 116, 139, 1.0),
            },
            Self::Plain => theme().foreground,
        }
    }
}

/// Five concise syntax-tokenized Typst lines rendered inside every Settings live preview card.
const GALLERY_CODE_LINES: [&[(&str, PreviewTokenKind)]; 5] = [
    &[
        ("#set ", PreviewTokenKind::Keyword),
        ("page", PreviewTokenKind::Function),
        ("(margin: ", PreviewTokenKind::Plain),
        ("2cm", PreviewTokenKind::Number),
        (")", PreviewTokenKind::Plain),
    ],
    &[
        ("#let ", PreviewTokenKind::Keyword),
        ("gauss", PreviewTokenKind::Function),
        ("(x) = ", PreviewTokenKind::Plain),
        ("calc.exp", PreviewTokenKind::Function),
        ("(-x*x)", PreviewTokenKind::Plain),
    ],
    &[
        ("= ", PreviewTokenKind::Operator),
        ("Wave Stability", PreviewTokenKind::String),
        (" <sec>", PreviewTokenKind::Number),
    ],
    &[
        ("$ ", PreviewTokenKind::Operator),
        ("integral_0^inf ", PreviewTokenKind::Keyword),
        ("e^(-x^2) dx", PreviewTokenKind::Plain),
        (" $", PreviewTokenKind::Operator),
    ],
    &[("// converges in O(n)", PreviewTokenKind::Comment)],
];

/// Interactive 2x7 native GPU live gallery rendered directly inside Settings beneath the Cursor
/// Trail Style selector.
///
/// Displays **Off** plus all 13 animated styles side by side in clickable syntax-highlighted
/// mini-editor cards driven by the shared [`CursorTrailRig`] GPU compositor engine (0 bytes of
/// media, ~22 KB RAM while visible, and automatic cleanup to 0% idle CPU the instant Settings
/// closes or switches tabs).
pub(crate) fn cursor_trail_gallery_view(
    style_sig: Signal<CursorMotionStyle>,
    speed_pct_sig: Signal<u16>,
    enabled_sig: Signal<bool>,
    trigger_sig: Signal<u64>,
    on_select_style: impl Fn(CursorMotionStyle) + Copy + 'static,
) -> impl IntoElement {
    let rigs: [CursorTrailRig; 14] = std::array::from_fn(|_| CursorTrailRig::new());
    let (init_row, init_rect) = GALLERY_WAYPOINTS[0];
    for rig in &rigs {
        rig.snap_geometry(init_rect);
    }

    let wp_index: Signal<usize> = signal(0);
    let active_row: Signal<usize> = signal(init_row);
    let active_caret: Signal<CursorRect> = signal(init_rect);
    let auto_play: Signal<bool> = signal(true);

    let jump_all = move || {
        let prev = active_caret.get_untracked();
        let next_idx = (wp_index.get_untracked() + 1) % GALLERY_WAYPOINTS.len();
        let (next_row, next_rect) = GALLERY_WAYPOINTS[next_idx];
        wp_index.set(next_idx);
        active_row.set(next_row);
        active_caret.set(next_rect);
        let speed_pct = speed_pct_sig.get_untracked();
        let mode = MotionMode::resolve(enabled_sig.get_untracked(), false, reduce_motion());
        for (i, style) in CursorMotionStyle::ALL.into_iter().enumerate() {
            rigs[i].drive_move(prev, next_rect, style, speed_pct, mode);
        }
    };

    let last_trigger: Signal<u64> = signal(trigger_sig.get_untracked());
    effect(move || {
        let tick = trigger_sig.get();
        if tick != last_trigger.get_untracked() {
            last_trigger.set(tick);
            jump_all();
        }
    });

    let alive = Rc::new(Cell::new(true));
    let alive_cleanup = Rc::clone(&alive);
    cleanup(move || {
        alive_cleanup.set(false);
    });
    let alive_loop = Rc::clone(&alive);
    spawn(async move {
        timer(Duration::from_millis(600)).await;
        while alive_loop.get() {
            if auto_play.get_untracked() && enabled_sig.get_untracked() && !reduce_motion() {
                jump_all();
            }
            let wait_ms = ((1750.0 * cursor_duration_scale(speed_pct_sig.get_untracked())).round()
                as u64)
                .clamp(1050, 3400);
            timer(Duration::from_millis(wait_ms)).await;
        }
    });

    let build_card = move |idx: usize| {
        let card_style = CursorMotionStyle::ALL[idx];
        let card_rig = rigs[idx];
        let fixed_style_sig = signal(card_style);
        let accent = card_style.preview_accent_color();
        let overlay_id = match card_style {
            CursorMotionStyle::Off => "cursor-trail-preview-off",
            CursorMotionStyle::Elastic => "cursor-trail-preview-elastic",
            CursorMotionStyle::Meteor => "cursor-trail-preview-meteor",
            CursorMotionStyle::Ember => "cursor-trail-preview-ember",
            CursorMotionStyle::Stardust => "cursor-trail-preview-stardust",
            CursorMotionStyle::Afterglow => "cursor-trail-preview-afterglow",
            CursorMotionStyle::Ripple => "cursor-trail-preview-ripple",
            CursorMotionStyle::Ink => "cursor-trail-preview-ink",
            CursorMotionStyle::Laser => "cursor-trail-preview-laser",
            CursorMotionStyle::Crosshair => "cursor-trail-preview-crosshair",
            CursorMotionStyle::Pulse => "cursor-trail-preview-pulse",
            CursorMotionStyle::Breeze => "cursor-trail-preview-breeze",
            CursorMotionStyle::Dust => "cursor-trail-preview-dust",
            CursorMotionStyle::Tornado => "cursor-trail-preview-tornado",
        };
        let is_selected = move || style_sig.get() == card_style;
        let num_label = if card_style == CursorMotionStyle::Off {
            "0".to_owned()
        } else {
            format!("#{}", card_style.index_number())
        };

        let mut code_rows = view()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(28.0))
            .right(px(6.0))
            .flex_col()
            .pt(px(8.0))
            .gap(px(0.0));
        for line_tokens in GALLERY_CODE_LINES {
            let mut row = view()
                .h(px(18.0))
                .flex_row()
                .items_center()
                .overflow_hidden();
            for &(tok_text, tok_kind) in line_tokens {
                row = row.child(
                    text(tok_text)
                        .text_size(px(10.5))
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || tok_kind.color()),
                );
            }
            code_rows = code_rows.child(row);
        }

        let mut gutter_rows = view()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(22.0))
            .bg(move || theme().secondary.opacity(0.65))
            .border_r(px(1.0))
            .border_color(move || theme().border.opacity(0.65))
            .flex_col()
            .pt(px(8.0))
            .items_center();
        for row_idx in 0..5usize {
            let label = match row_idx {
                0 => "1",
                1 => "2",
                2 => "3",
                3 => "4",
                _ => "5",
            };
            gutter_rows = gutter_rows.child(
                view().h(px(18.0)).items_center().justify_center().child(
                    text(label)
                        .text_size(px(10.0))
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || {
                            if active_row.get() == row_idx {
                                accent
                            } else {
                                theme().muted_foreground.opacity(0.75)
                            }
                        }),
                ),
            );
        }

        button()
            .test_id(card_style.gallery_card_test_id())
            .accessibility_label(format!(
                "Select {} cursor trail ({})",
                card_style.label(),
                card_style.short_tagline()
            ))
            .cursor(Cursor::Pointer)
            .flex_1()
            .min_w(px(0.0))
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.0))
            .border_curve(BorderCurve::Continuous)
            .border_1()
            .border_color(move || {
                if is_selected() {
                    theme().primary
                } else {
                    theme().border
                }
            })
            .bg(move || theme().card)
            .hover(|s| s.border_color(move || theme().primary.opacity(0.75)))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .on_press(move || {
                on_select_style(card_style);
                jump_all();
            })
            .child(
                view()
                    .w_full()
                    .h(px(28.0))
                    .px(px(9.0))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .bg(move || {
                        if is_selected() {
                            theme().primary.opacity(0.11)
                        } else {
                            theme().secondary.opacity(0.45)
                        }
                    })
                    .border_b(px(1.0))
                    .border_color(move || theme().border.opacity(0.75))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                text(num_label)
                                    .text_size(px(10.0))
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || accent),
                            )
                            .child(
                                text(card_style.label())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(when(is_selected, move || {
                                view()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(move || theme().primary)
                                    .child(
                                        text("Active")
                                            .text_size(px(9.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || theme().primary_foreground),
                                    )
                            })),
                    )
                    .child(
                        text(card_style.short_tagline())
                            .text_size(px(10.5))
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .h(px(106.0))
                    .relative()
                    .overflow_hidden()
                    .bg(move || theme().background)
                    .child(
                        view()
                            .absolute()
                            .left(px(22.0))
                            .right_0()
                            .top(move || px(8.0 + active_row.get() as f32 * 18.0))
                            .h(px(18.0))
                            .bg(move || accent.opacity(0.10)),
                    )
                    .child(gutter_rows)
                    .child(code_rows)
                    .child(
                        view()
                            .absolute()
                            .left(move || px(active_caret.get().x))
                            .top(move || px(active_caret.get().y))
                            .w(move || px(active_caret.get().width))
                            .h(move || px(active_caret.get().height))
                            .rounded(px(1.5))
                            .bg(move || {
                                if enabled_sig.get() {
                                    accent
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
                    .child(card_rig.overlay_view_with_id(
                        overlay_id,
                        move || {
                            if ecclesia_ui::rail_icons::active_dark_mode() {
                                accent.dark
                            } else {
                                accent.light
                            }
                        },
                        fixed_style_sig,
                    )),
            )
    };

    let mut gallery = view()
        .test_id("cursor-trail-live-preview")
        .flex_col()
        .gap(px(8.0))
        .w_full()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    text(move || style_sig.get().description())
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            button()
                                .test_id("cursor-trail-preview-auto-btn")
                                .accessibility_label("Toggle auto preview jumps")
                                .cursor(Cursor::Pointer)
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().secondary)
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .on_press(move || auto_play.update(|v| *v = !*v))
                                .child(
                                    text(move || {
                                        if auto_play.get() {
                                            "Auto: On"
                                        } else {
                                            "Auto: Off"
                                        }
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            button()
                                .test_id("cursor-trail-preview-jump-btn")
                                .accessibility_label("Jump all cursor trail previews")
                                .cursor(Cursor::Pointer)
                                .px(px(9.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .border_1()
                                .border_color(move || theme().primary.opacity(0.45))
                                .bg(move || theme().primary)
                                .hover(|s| s.opacity(0.92))
                                .active(|s| s.opacity(0.82))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(jump_all)
                                .child(
                                    text("Jump All")
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        ),
                ),
        );

    // 7 symmetrical rows x 2 cards = 14 cards (Off + #1..#13).
    for row_idx in 0..7usize {
        gallery = gallery.child(
            view()
                .w_full()
                .flex_row()
                .gap(px(10.0))
                .child(build_card(row_idx * 2))
                .child(build_card(row_idx * 2 + 1)),
        );
    }

    gallery
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_motion_style_defaults_to_elastic_and_round_trips_all_fourteen_variants() {
        assert_eq!(CursorMotionStyle::default(), CursorMotionStyle::Elastic);
        assert_eq!(CursorMotionStyle::ALL.len(), 14);
        assert!(!CursorMotionStyle::Off.is_active());
        assert_eq!(CursorMotionStyle::Off.index_number(), 0);
        assert_eq!(CursorMotionStyle::Elastic.index_number(), 1);
        assert_eq!(CursorMotionStyle::Tornado.index_number(), 13);

        for (idx, style) in CursorMotionStyle::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(style.index_number()), idx);
            let parsed: CursorMotionStyle = style
                .as_str()
                .parse()
                .expect("canonical key must parse cleanly");
            assert_eq!(parsed, style);
            assert!(!style.label().is_empty());
            assert!(!style.description().is_empty());
            assert!(!style.short_tagline().is_empty());
            if style != CursorMotionStyle::Off {
                assert!(style.is_active());
            }
            let expected_next = CursorMotionStyle::ALL[(idx + 1) % CursorMotionStyle::ALL.len()];
            assert_eq!(style.next(), expected_next);
        }

        // Legacy & friendly aliases upgrade cleanly to renamed styles.
        assert_eq!(
            "warp".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Elastic)
        );
        assert_eq!(
            "comet".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Meteor)
        );
        assert_eq!(
            "blaze".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Ember)
        );
        assert_eq!(
            "sparks".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Stardust)
        );
        assert_eq!(
            "echo".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Afterglow)
        );
        assert_eq!(
            "wind".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Breeze)
        );
        assert_eq!(
            "vortex".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Tornado)
        );
        assert_eq!(
            "glow".parse::<CursorMotionStyle>(),
            Ok(CursorMotionStyle::Pulse)
        );
        assert!("invalid-style".parse::<CursorMotionStyle>().is_err());
    }

    #[test]
    fn elastic_corner_lead_flags_separate_leading_and_trailing_edges() {
        assert_eq!(
            elastic_corner_lead_flags(120.0, 0.0, 4.0, 18.0),
            [false, true, true, false]
        );
        assert_eq!(
            elastic_corner_lead_flags(0.0, 80.0, 4.0, 18.0),
            [false, false, true, true]
        );
        assert_eq!(
            elastic_corner_lead_flags(0.0, -80.0, 4.0, 18.0),
            [true, true, false, false]
        );
    }

    #[test]
    fn stardust_star_polygons_alternate_outer_tips_and_inner_valleys() {
        for (idx, &(x, y)) in FIVE_POINT_STAR_VERTS.iter().enumerate() {
            let r = x.hypot(y);
            let expected = if idx % 2 == 0 { 1.0 } else { 0.42 };
            assert!(
                (r - expected).abs() < 0.002,
                "5-point star vertex {idx} radius {r} != {expected}"
            );
        }
        for (idx, &(x, y)) in FOUR_POINT_STAR_VERTS.iter().enumerate() {
            let r = x.hypot(y);
            let expected = if idx % 2 == 0 {
                1.0
            } else {
                0.26_f32.hypot(0.26)
            };
            assert!(
                (r - expected).abs() < 0.002,
                "4-point star vertex {idx} radius {r} != {expected}"
            );
        }
    }

    #[test]
    fn deterministic_jitter_stays_within_unit_bounds() {
        for slot in 0..MAX_TRAIL_PARTICLES {
            let v = deterministic_jitter(142.5, -36.0, slot, 7);
            assert!(
                (-1.0..=1.0).contains(&v),
                "jitter out of bounds for slot {slot}: {v}"
            );
        }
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
    fn cursor_speed_percentage_clamps_and_scales_durations_inversely() {
        assert_eq!(clamp_cursor_speed_pct(10), CURSOR_SPEED_PCT_MIN);
        assert_eq!(clamp_cursor_speed_pct(100), CURSOR_SPEED_PCT_DEFAULT);
        assert_eq!(clamp_cursor_speed_pct(400), CURSOR_SPEED_PCT_MAX);
        assert!((cursor_duration_scale(100) - 1.0).abs() < 1e-6);
        assert!((cursor_duration_scale(50) - 2.0).abs() < 1e-6);
        assert!((cursor_duration_scale(200) - 0.5).abs() < 1e-6);

        let a = CursorRect::try_new(40.0, 100.0, 2.0, 18.0).expect("a");
        let jumped = CursorRect::try_new(160.0, 280.0, 2.0, 18.0).expect("jumped");
        let base = scaled_cursor_move_metrics(a, jumped, 100).expect("base");
        let slower = scaled_cursor_move_metrics(a, jumped, 50).expect("slower");
        let faster = scaled_cursor_move_metrics(a, jumped, 200).expect("faster");
        assert!((slower.fade_ms - base.fade_ms * 2.0).abs() < 1e-4);
        assert!((slower.head_spring_ms - base.head_spring_ms * 2.0).abs() < 1e-4);
        assert!((slower.tail_spring_ms - base.tail_spring_ms * 2.0).abs() < 1e-4);
        assert!((faster.fade_ms - base.fade_ms * 0.5).abs() < 1e-4);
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
