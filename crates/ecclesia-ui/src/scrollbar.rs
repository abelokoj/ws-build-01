//! Global Notepad++-inspired auto-expanding bounded-length scrollbar for Ecclesia Editor
//! (`editor()`, all `scroll()` / `list()` views, Settings, Side Panels, Modals, and Popup Windows).
//!
//! - **Default Expanded Width & Minimum 4 cm Thumb Height:** expands to `16 px`
//!   (`SCROLLBAR_TRACK_WIDTH_PX`) with a grab-friendly **4.0 to 5.3 cm** bounded thumb
//!   (`152 px..=200 px` at 96 dpi, capped at `60%` of the rail on tiny popups so even very long
//!   documents never shrink the scrollbar thumb below 4 cm on standard panes).
//! - **Idle Visible Slim State:** when inactive (pointer outside the scrollbar edge and not
//!   dragging), smoothly collapses to a clean, clearly visible `6 px` strip (`4 px` rounded pill)
//!   flush against the viewport edge so your scroll position stays visible without crowding content.
//! - **Hover Auto-Expand:** moving the mouse into the `16 px` edge zone smoothly expands the track
//!   and thumb to the full `16 px` width (`12 px` thumb inside a subtle Notepad++/Fluent trough)
//!   for effortless grabbing and dragging, staying locked open for the full duration of any drag.
//! - **Overflow-Only:** stays completely hidden (`opacity: 0`, `PointerEvents::None`) on popups
//!   and views whose content fits without scrolling.

use std::time::Duration;

use nsh_base::theme;
use nsh_core::element::{
    AnyElement, AnyValue, BuiltInScrollbar, ClaimRequest, NodeRef, TouchClaim, next_frame,
    set_builtin_scrollbars, watch_scroll,
};
use nsh_core::geometry::{Along as _, Axis, Bounds, DefiniteLength, Length, Point, Points, px};
use nsh_core::prelude::*;

/// Compact resting scrollbar width in logical points when inactive (`6 px` slot / `4 px` pill),
/// keeping scroll position visibly anchored at the edge without obscuring editor or popup content.
pub const SCROLLBAR_IDLE_WIDTH_PX: f32 = 6.0;

/// Full expanded scrollbar track thickness in logical points (`16 px`, matching `EcclesiaPDF`).
pub const SCROLLBAR_TRACK_WIDTH_PX: f32 = 16.0;

/// Minimum scrollbar thumb length in logical points (`152 px >= 4.0 cm` at standard 96 dpi,
/// where `4.0 cm = (4.0 / 2.54) * 96.0 = 151.18 px`), ensuring the thumb never becomes too short
/// even on 100,000+ px documents.
pub const SCROLLBAR_MIN_THUMB_PX: f32 = 152.0;

/// Maximum scrollbar thumb length in logical points (`200 px ~= 5.29 cm` at 96 dpi).
pub const SCROLLBAR_MAX_THUMB_PX: f32 = 200.0;

/// Maximum share of the track rail a thumb may occupy (`60%`), guaranteeing at least `152 px`
/// (`>= 4.0 cm`) on any pane `>= 254 px` tall while still leaving `>= 40%` travel space on tiny
/// popups and inline peek views.
pub const SCROLLBAR_MAX_RAIL_FRACTION: f32 = 0.60;

/// Duration of the hover expand animation in milliseconds.
const SCROLLBAR_EXPAND_MS: f32 = 110.0;

/// Brief grace delay before collapsing after the pointer leaves the scrollbar zone, preventing
/// jitter when moving slightly near the edge.
const SCROLLBAR_COLLAPSE_DELAY_MS: u64 = 160;

/// Duration of the collapse-to-idle animation in milliseconds.
const SCROLLBAR_COLLAPSE_MS: f32 = 150.0;

/// Computes the bounded thumb length in logical points for a track of length `rail`, viewport
/// extent `view`, and scrollable content extent `content`.
///
/// Returns `0.0` when the content fits inside the viewport (`content <= view + 1.0`) or when the
/// track has not been laid out yet (`rail <= 0.0`). Otherwise returns a thumb length of at least
/// **4 cm** (`SCROLLBAR_MIN_THUMB_PX..=SCROLLBAR_MAX_THUMB_PX`, i.e. `152..=200 px` at 96 dpi),
/// scaling down gracefully only when the container's entire rail is shorter than `~254 px`.
#[must_use]
pub fn compute_bounded_thumb_length(rail: f32, view: f32, content: f32) -> f32 {
    compute_bounded_thumb_length_with(
        rail,
        view,
        content,
        SCROLLBAR_MIN_THUMB_PX,
        SCROLLBAR_MAX_THUMB_PX,
    )
}

#[must_use]
fn compute_bounded_thumb_length_with(
    rail: f32,
    view: f32,
    content: f32,
    min_thumb: f32,
    max_thumb: f32,
) -> f32 {
    if !rail.is_finite()
        || !view.is_finite()
        || !content.is_finite()
        || rail <= 0.0
        || view <= 0.0
        || content <= view + 1.0
    {
        return 0.0;
    }
    let hi_bound = max_thumb.max(min_thumb).max(24.0);
    let max_cap = hi_bound.min((rail * SCROLLBAR_MAX_RAIL_FRACTION).max(24.0_f32.min(rail)));
    let min_cap = min_thumb.max(24.0_f32.min(rail)).min(max_cap);
    let proportional = rail * view / content.max(1.0);
    proportional.clamp(min_cap, max_cap)
}

/// Computes the interpolated visible scrollbar thickness in logical points between `idle_width`
/// (`expand_t == 0.0`) and `expanded_width` (`expand_t == 1.0`).
#[must_use]
pub fn compute_scrollbar_display_width(idle_width: f32, expanded_width: f32, expand_t: f32) -> f32 {
    let hi = expanded_width.max(2.0);
    let lo = idle_width.clamp(2.0, hi);
    let t = expand_t.clamp(0.0, 1.0);
    lo + (hi - lo) * t
}

/// Computes the inner track padding (`1.0 px` when slim/idle -> `2.0 px` when fully expanded).
#[must_use]
pub fn compute_scrollbar_padding(expand_t: f32) -> f32 {
    1.0 + expand_t.clamp(0.0, 1.0)
}

/// Configuration payload passed to [`ecclesia_builtin_scrollbar`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundedScrollbarConfig {
    /// Resting idle width in logical points when inactive (still clearly visible).
    pub idle_width_px: f32,
    /// Full expanded track thickness in logical points when hovered or dragged.
    pub track_width_px: f32,
    /// Minimum thumb length in logical points.
    pub min_thumb_px: f32,
    /// Maximum thumb length in logical points.
    pub max_thumb_px: f32,
}

impl Default for BoundedScrollbarConfig {
    fn default() -> Self {
        Self {
            idle_width_px: SCROLLBAR_IDLE_WIDTH_PX,
            track_width_px: SCROLLBAR_TRACK_WIDTH_PX,
            min_thumb_px: SCROLLBAR_MIN_THUMB_PX,
            max_thumb_px: SCROLLBAR_MAX_THUMB_PX,
        }
    }
}

/// Installs Ecclesia's global auto-expanding bounded-thumb scrollbar across all `scroll()`,
/// `list()`, and `editor()` views (including settings, modals, panels, and popup windows).
pub fn install_global_scrollbar() {
    set_builtin_scrollbars(
        ecclesia_builtin_scrollbar,
        Some(AnyValue::new(BoundedScrollbarConfig::default())),
    );
}

/// Built-in NSH scrollbar factory invoked automatically for every scrollable view.
pub fn ecclesia_builtin_scrollbar(of: &BuiltInScrollbar) -> Option<AnyElement> {
    let cfg = of
        .app_theme
        .as_ref()
        .and_then(|v| v.clone().take::<BoundedScrollbarConfig>())
        .unwrap_or_default();
    Some(
        ecclesia_bounded_scrollbar()
            .target(of.target)
            .horizontal(of.horizontal)
            .idle_width_px(cfg.idle_width_px)
            .track_width_px(cfg.track_width_px)
            .min_thumb_px(cfg.min_thumb_px)
            .max_thumb_px(cfg.max_thumb_px)
            .into_element(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DragState {
    /// Rail position where the thumb started when the drag began (keeps the thumb anchored
    /// under the pointer even when content length changes mid-drag, matching NSH v0.9.0 `#4874`).
    from_pos: f32,
    /// Current rail position where the pointer holds the thumb.
    at_pos: f32,
    dragging: bool,
}

#[derive(Debug, Clone, PartialEq, Props)]
struct EcclesiaBoundedScrollbarProps {
    target: nsh_core::NodeId,
    #[prop(default)]
    horizontal: bool,
    #[prop(default = SCROLLBAR_IDLE_WIDTH_PX)]
    idle_width_px: f32,
    #[prop(default = SCROLLBAR_TRACK_WIDTH_PX)]
    track_width_px: f32,
    #[prop(default = SCROLLBAR_MIN_THUMB_PX)]
    min_thumb_px: f32,
    #[prop(default = SCROLLBAR_MAX_THUMB_PX)]
    max_thumb_px: f32,
}

#[component]
fn EcclesiaBoundedScrollbar(props: EcclesiaBoundedScrollbarProps) -> impl IntoElement {
    let target = props.target;
    let axis = if props.horizontal {
        Axis::Horizontal
    } else {
        Axis::Vertical
    };
    let idle_w = props.idle_width_px;
    let track_w = props.track_width_px;
    let min_thumb = props.min_thumb_px;
    let max_thumb = props.max_thumb_px;

    let metrics: Signal<Option<ScrollEvent>> = signal(None);
    let rail: Signal<f32> = signal(0.0);
    let rail_origin = stored(Point::<Points>::default());
    let drag: Signal<Option<DragState>> = signal(None);
    let over_track = signal(false);
    let over_thumb = signal(false);
    let expand_t = signal(0.0_f32);
    let anim_gen = signal(0_u64);

    // Smoothly expand from `idle_w` (6px visible strip) to `track_w` (16px easy-grab bar) when
    // the pointer enters the scrollbar edge zone or drags the thumb, and collapse smoothly after
    // leaving (with a 160ms anti-flicker grace delay; 0% idle CPU when settled). Snaps immediately
    // when OS Reduce Motion is enabled.
    effect(move || {
        let want_expanded = over_track.get() || over_thumb.get() || drag.get().is_some();
        let target_t = if want_expanded { 1.0_f32 } else { 0.0_f32 };
        if nsh_core::prelude::reduce_motion() {
            let next_gen = anim_gen.get_untracked().wrapping_add(1);
            anim_gen.set(next_gen);
            expand_t.set(target_t);
            return;
        }
        let start_t = expand_t.get_untracked();
        if (start_t - target_t).abs() < 0.005 {
            expand_t.set(target_t);
            return;
        }
        let next_gen = anim_gen.get_untracked().wrapping_add(1);
        anim_gen.set(next_gen);

        spawn(async move {
            if !want_expanded {
                timer(Duration::from_millis(SCROLLBAR_COLLAPSE_DELAY_MS)).await;
                if anim_gen.get_untracked() != next_gen {
                    return;
                }
            }
            let from_t = expand_t.get_untracked();
            let duration_ms = if want_expanded {
                SCROLLBAR_EXPAND_MS
            } else {
                SCROLLBAR_COLLAPSE_MS
            };
            let started = std::time::Instant::now();
            loop {
                next_frame().await;
                if anim_gen.get_untracked() != next_gen {
                    return;
                }
                let elapsed_ms = started.elapsed().as_secs_f32() * 1000.0;
                let progress = (elapsed_ms / duration_ms).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - progress).powi(3);
                let next_val = from_t + (target_t - from_t) * eased;
                expand_t.set(next_val);
                if progress >= 1.0 {
                    expand_t.set(target_t);
                    break;
                }
            }
        });
    });

    let along = move || -> Option<(f32, f32, f32)> {
        let m = metrics.get()?;
        Some((
            m.size.along(axis).0,
            m.content_size.along(axis).0,
            m.offset.along(axis).0,
        ))
    };

    let range =
        move || -> f32 { along().map_or(0.0, |(view, content, _)| (content - view).max(0.0)) };

    let scrolls = move || -> bool { range() > 1.0 };

    let thumb_len = move || -> f32 {
        let r = rail.get();
        let Some((view, content, _)) = along() else {
            return 0.0;
        };
        compute_bounded_thumb_length_with(r, view, content, min_thumb, max_thumb)
    };

    let thumb_pos = move || -> f32 {
        let max_scroll = range();
        let Some((_, _, offset)) = along() else {
            return 0.0;
        };
        if max_scroll <= 0.0 {
            return 0.0;
        }
        let travel = (rail.get() - thumb_len()).max(0.0);
        travel * (offset / max_scroll).clamp(0.0, 1.0)
    };

    let scroll_to_offset = move |offset: f32, animated: bool| {
        let Some(now) = metrics.get_untracked() else {
            return;
        };
        let mut to = now.offset;
        match axis {
            Axis::Horizontal => to.x = px(offset),
            Axis::Vertical => to.y = px(offset),
        }
        NodeRef(target).scroll_to(to, animated);
        if !animated {
            metrics.set(Some(ScrollEvent { offset: to, ..now }));
        }
    };

    let offset_for_thumb_pos = move |pos: f32| -> f32 {
        untracked(|| {
            let travel = (rail.get() - thumb_len()).max(0.0);
            if travel <= 0.0 {
                return 0.0;
            }
            (pos / travel).clamp(0.0, 1.0) * range()
        })
    };

    watch_scroll(
        move || Some(target),
        move |e: &ScrollEvent| {
            let before = metrics.get_untracked();
            let mut next = *e;
            if let Some(prev) = before
                && drag.get_untracked().is_some_and(|d| d.dragging)
            {
                match axis {
                    Axis::Horizontal => next.offset.x = prev.offset.x,
                    Axis::Vertical => next.offset.y = prev.offset.y,
                }
            }
            metrics.set(Some(next));
            // NSH v0.9.0 `#4874`: if content length or viewport size changes mid-drag (e.g.
            // editor soft-wrap measurement or dynamic preview pages), re-anchor scroll offset to
            // the rail position under the pointer so the thumb never slips away mid-drag.
            let resized = before.is_some_and(|b| {
                b.content_size.along(axis) != e.content_size.along(axis)
                    || b.size.along(axis) != e.size.along(axis)
            });
            if resized
                && let Some(d) = drag.get_untracked()
                && d.dragging
            {
                scroll_to_offset(offset_for_thumb_pos(d.at_pos), false);
            }
        },
    );

    let press_thumb = move || {
        let pos = untracked(thumb_pos);
        drag.set(Some(DragState {
            from_pos: pos,
            at_pos: pos,
            dragging: true,
        }));
        // Immediately command the current offset with `animated = false` so NSH interrupts any
        // in-flight wheel/momentum glide and `editor()` cancels any programmatic glide on grant,
        // preventing background wheel momentum from drifting under a held thumb.
        if let Some((_, _, cur_offset)) = untracked(along) {
            scroll_to_offset(cur_offset, false);
        }
    };

    let press_track = move |at: Point<Points>| {
        let along_pt = at.along(axis).0 - rail_origin.get().along(axis).0;
        let t_len = untracked(thumb_len);
        let travel = untracked(|| (rail.get() - t_len).max(0.0));
        let pos = (along_pt - t_len * 0.5).clamp(0.0, travel);
        drag.set(Some(DragState {
            from_pos: pos,
            at_pos: pos,
            dragging: true,
        }));
        scroll_to_offset(offset_for_thumb_pos(pos), false);
    };

    let drag_by = move |delta: f32| {
        let Some(d) = drag.get_untracked() else {
            return;
        };
        let travel = untracked(|| (rail.get() - thumb_len()).max(0.0));
        if travel <= 0.0 {
            return;
        }
        let next_pos = (d.from_pos + delta).clamp(0.0, travel);
        drag.set(Some(DragState {
            from_pos: d.from_pos,
            at_pos: next_pos,
            dragging: true,
        }));
        scroll_to_offset(offset_for_thumb_pos(next_pos), false);
    };

    let release = move || {
        if drag.get_untracked().is_some() {
            drag.set(None);
        }
    };

    let visible_pe = move || {
        if scrolls() {
            PointerEvents::Auto
        } else {
            PointerEvents::None
        }
    };

    let passthrough_pe = move || {
        if scrolls() {
            PointerEvents::BoxNone
        } else {
            PointerEvents::None
        }
    };

    let thumb_pill = view()
        .flex_1()
        .cursor(Cursor::Pointer)
        .rounded(px(999.0))
        .bg(move || {
            if drag.get().is_some() {
                theme().foreground.opacity(0.84)
            } else if over_thumb.get() {
                theme().foreground.opacity(0.68)
            } else {
                let t = expand_t.get();
                theme().foreground.opacity(0.48 + 0.14 * t)
            }
        })
        .on_mouse_enter(move |_: &MouseEvent| over_thumb.set(true))
        .on_mouse_leave(move |_: &MouseEvent| over_thumb.set(false))
        .claim_touches(TouchClaim::on_start().ask(|req: &ClaimRequest| req.claim()))
        .keep_touches(true)
        .on_responder_grant(move |_: &ResponderEvent| press_thumb())
        .on_responder_move(move |e: &ResponderEvent| drag_by(e.gesture.delta.along(axis).0))
        .on_responder_release(move |_: &ResponderEvent| release())
        .on_responder_terminate(move |_: &ResponderEvent| release());

    let holder = view()
        .flex_shrink_0()
        .map(|v| match axis {
            Axis::Vertical => v
                .flex_col()
                .w_full()
                .h(move || Length::from(px(thumb_len())))
                .translate_y(move || DefiniteLength::from(px(thumb_pos()))),
            Axis::Horizontal => v
                .flex_row()
                .h_full()
                .w(move || Length::from(px(thumb_len())))
                .translate_x(move || DefiniteLength::from(px(thumb_pos()))),
        })
        .pointer_events(passthrough_pe)
        .child(thumb_pill);

    let rail_view = view()
        .flex_1()
        .map(|v| match axis {
            Axis::Vertical => v.flex_col(),
            Axis::Horizontal => v.flex_row(),
        })
        .pointer_events(passthrough_pe)
        .on_layout(move |frame: &Bounds<Points>| {
            rail_origin.replace(frame.origin);
            let next_rail = frame.size.along(axis).0;
            if (next_rail - rail.get_untracked()).abs() > 0.25 {
                rail.set(next_rail);
            }
        })
        .child(holder);

    // Visible track anchored flush to the right/bottom edge: slim (`idle_w`, transparent trough)
    // when inactive, smoothly expanding inward to full `track_w` with subtle Notepad++/Fluent
    // trough + hairline divider on hover or drag.
    let visual_track = view()
        .overflow_hidden()
        .p(move || px(compute_scrollbar_padding(expand_t.get())))
        .map(|v| match axis {
            Axis::Vertical => v
                .h_full()
                .w(move || {
                    Length::from(px(compute_scrollbar_display_width(
                        idle_w,
                        track_w,
                        expand_t.get(),
                    )))
                })
                .flex_col()
                .border_l_1()
                .border_color(move || theme().border.opacity(0.55 * expand_t.get())),
            Axis::Horizontal => v
                .w_full()
                .h(move || {
                    Length::from(px(compute_scrollbar_display_width(
                        idle_w,
                        track_w,
                        expand_t.get(),
                    )))
                })
                .flex_row()
                .border_t_1()
                .border_color(move || theme().border.opacity(0.55 * expand_t.get())),
        })
        .bg(move || theme().sidebar.opacity(0.72 * expand_t.get()))
        .pointer_events(passthrough_pe)
        .child(rail_view);

    // Full-width (`track_w`) hover/hit detection edge gutter so the user never has to hunt for
    // the slim idle strip; moving the cursor anywhere into this edge strip expands the bar cleanly.
    let hover_gutter = view()
        .absolute()
        .overflow_hidden()
        .role(AccessibilityRole::Scrollbar)
        .accessibility_orientation(Some(axis))
        .cursor(Cursor::Default)
        .map(|v| match axis {
            Axis::Vertical => v
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(track_w))
                .flex_row()
                .justify_end()
                .label("Vertical scrollbar"),
            Axis::Horizontal => v
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(track_w))
                .flex_col()
                .justify_end()
                .label("Horizontal scrollbar"),
        })
        .opacity(move || if scrolls() { 1.0_f32 } else { 0.0_f32 })
        .pointer_events(visible_pe)
        .on_mouse_enter(move |_: &MouseEvent| over_track.set(true))
        .on_mouse_leave(move |_: &MouseEvent| over_track.set(false))
        .claim_touches(TouchClaim::on_start().ask(|req: &ClaimRequest| req.claim()))
        .keep_touches(true)
        .on_responder_grant(move |e: &ResponderEvent| press_track(e.location))
        .on_responder_move(move |e: &ResponderEvent| drag_by(e.gesture.delta.along(axis).0))
        .on_responder_release(move |_: &ResponderEvent| release())
        .on_responder_terminate(move |_: &ResponderEvent| release())
        .child(visual_track);

    view()
        .pointer_events(PointerEvents::BoxNone)
        .child(hover_gutter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_length_enforces_four_cm_minimum_and_graceful_short_popup_clamping() {
        const FOUR_CM_AT_96_DPI_PX: f32 = (4.0 / 2.54) * 96.0;
        const {
            assert!(
                SCROLLBAR_MIN_THUMB_PX >= FOUR_CM_AT_96_DPI_PX,
                "SCROLLBAR_MIN_THUMB_PX must be at least 4.0 cm at 96 logical DPI"
            );
            assert!(
                SCROLLBAR_MAX_THUMB_PX > SCROLLBAR_MIN_THUMB_PX,
                "SCROLLBAR_MAX_THUMB_PX must sit harmoniously above SCROLLBAR_MIN_THUMB_PX"
            );
        }

        // Non-overflowing content: hidden (0 px).
        assert_eq!(compute_bounded_thumb_length(800.0, 800.0, 800.0), 0.0);
        assert_eq!(compute_bounded_thumb_length(800.0, 800.0, 600.0), 0.0);
        assert_eq!(compute_bounded_thumb_length(f32::NAN, 800.0, 1600.0), 0.0);

        // Short file (1.2x viewport): capped cleanly at SCROLLBAR_MAX_THUMB_PX (200 px ~= 5.29 cm).
        let short_thumb = compute_bounded_thumb_length(800.0, 800.0, 960.0);
        assert!(
            (SCROLLBAR_MIN_THUMB_PX..=SCROLLBAR_MAX_THUMB_PX).contains(&short_thumb),
            "short file thumb must stay within 152..=200 px, got {short_thumb}"
        );

        // 2-page Typst doc: also bounded within 152..=200 px.
        let two_page = compute_bounded_thumb_length(800.0, 760.0, 1500.0);
        assert!(
            (SCROLLBAR_MIN_THUMB_PX..=SCROLLBAR_MAX_THUMB_PX).contains(&two_page),
            "2-page thumb must stay within 152..=200 px, got {two_page}"
        );

        // Huge 147-page Typst doc (~120,000 px) and 1,000,000 px log file: never shrinks below 4 cm (152 px)!
        for huge_content in [90_000.0, 150_000.0, 1_000_000.0] {
            for standard_rail in [280.0, 540.0, 800.0, 1080.0] {
                let thumb =
                    compute_bounded_thumb_length(standard_rail, standard_rail, huge_content);
                assert!(
                    thumb >= FOUR_CM_AT_96_DPI_PX && (thumb - SCROLLBAR_MIN_THUMB_PX).abs() < 1e-4,
                    "rail={standard_rail}, content={huge_content}: expected >= 4 cm (152 px), got {thumb}"
                );
                assert!(
                    standard_rail - thumb >= standard_rail * 0.39,
                    "rail={standard_rail}: must preserve meaningful scroll travel room"
                );
            }
        }

        // Tiny popups (< 254 px tall, e.g. 200 px or 156 px inline diff peek): scales down gracefully
        // to 60% of rail so 40% travel room always remains.
        let short_popup = compute_bounded_thumb_length(200.0, 200.0, 50_000.0);
        assert!(
            (119.9..=120.1).contains(&short_popup),
            "200 px popup thumb must clamp gracefully to 60% (120 px), got {short_popup}"
        );
        let inline_peek = compute_bounded_thumb_length(156.0, 156.0, 20_000.0);
        assert!(
            (24.0..=94.0).contains(&inline_peek),
            "156 px inline peek thumb must fit <= 60% of rail, got {inline_peek}"
        );
    }

    #[test]
    fn auto_expanding_width_stays_visible_when_idle_and_expands_to_default_on_hover() {
        let idle =
            compute_scrollbar_display_width(SCROLLBAR_IDLE_WIDTH_PX, SCROLLBAR_TRACK_WIDTH_PX, 0.0);
        let mid =
            compute_scrollbar_display_width(SCROLLBAR_IDLE_WIDTH_PX, SCROLLBAR_TRACK_WIDTH_PX, 0.5);
        let expanded =
            compute_scrollbar_display_width(SCROLLBAR_IDLE_WIDTH_PX, SCROLLBAR_TRACK_WIDTH_PX, 1.0);
        assert_eq!(idle, 6.0, "idle scrollbar remains visible at 6px");
        assert_eq!(mid, 11.0, "midpoint interpolates smoothly");
        assert_eq!(expanded, 16.0, "hovered scrollbar expands to default 16px");
        assert_eq!(compute_scrollbar_padding(0.0), 1.0);
        assert_eq!(compute_scrollbar_padding(1.0), 2.0);
    }
}
