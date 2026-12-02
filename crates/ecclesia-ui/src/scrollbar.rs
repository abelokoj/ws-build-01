//! Global bounded-length scrollbar for Ecclesia Editor (`editor()` and all `scroll()` views).
//!
//! Keeps the wide `16 px` track width from `EcclesiaPDF` while bounding the thumb length to
//! roughly **3–4 cm** (`104 px..=148 px` at 96 dpi, and never more than 45% of the track rail)
//! so short documents never produce an excessively long full-height thumb and 147+ page
//! documents stay effortless to grab and drag.

use nsh_base::theme;
use nsh_core::element::{
    AnyElement, AnyValue, BuiltInScrollbar, ClaimRequest, NodeRef, TouchClaim,
    set_builtin_scrollbars, watch_scroll,
};
use nsh_core::geometry::{Along as _, Axis, Bounds, DefiniteLength, Length, Point, Points, px};
use nsh_core::prelude::*;

/// Scrollbar track thickness in logical points (`16 px`, matching `EcclesiaPDF`).
pub const SCROLLBAR_TRACK_WIDTH_PX: f32 = 16.0;

/// Minimum scrollbar thumb length in logical points (`104 px ≈ 2.75 cm` at 96 dpi).
pub const SCROLLBAR_MIN_THUMB_PX: f32 = 104.0;

/// Maximum scrollbar thumb length in logical points (`148 px ≈ 3.92 cm` at 96 dpi).
pub const SCROLLBAR_MAX_THUMB_PX: f32 = 148.0;

/// Maximum share of the track rail a thumb may occupy on short panels (`45%`), ensuring there is
/// always meaningful travel space along the rail.
const SCROLLBAR_MAX_RAIL_FRACTION: f32 = 0.45;

/// Computes the bounded thumb length in logical points for a track of length `rail`, viewport
/// extent `view`, and scrollable content extent `content`.
///
/// Returns `0.0` when the content fits inside the viewport (`content <= view + 1.0`) or when the
/// track has not been laid out yet (`rail <= 0.0`). Otherwise returns a thumb length clamped to
/// approximately **3–4 cm** (`SCROLLBAR_MIN_THUMB_PX..=SCROLLBAR_MAX_THUMB_PX`, scaled down only
/// if the panel itself is shorter than ~330 px).
#[must_use]
pub fn compute_bounded_thumb_length(rail: f32, view: f32, content: f32) -> f32 {
    if rail <= 0.0 || view <= 0.0 || content <= view + 1.0 {
        return 0.0;
    }
    let max_cap = SCROLLBAR_MAX_THUMB_PX.min((rail * SCROLLBAR_MAX_RAIL_FRACTION).max(24.0));
    let min_cap = SCROLLBAR_MIN_THUMB_PX.min(max_cap);
    let proportional = rail * view / content.max(1.0);
    proportional.clamp(min_cap, max_cap)
}

/// Configuration payload passed to [`ecclesia_builtin_scrollbar`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundedScrollbarConfig {
    /// Track thickness in logical points.
    pub track_width_px: f32,
    /// Minimum thumb length in logical points.
    pub min_thumb_px: f32,
    /// Maximum thumb length in logical points.
    pub max_thumb_px: f32,
}

impl Default for BoundedScrollbarConfig {
    fn default() -> Self {
        Self {
            track_width_px: SCROLLBAR_TRACK_WIDTH_PX,
            min_thumb_px: SCROLLBAR_MIN_THUMB_PX,
            max_thumb_px: SCROLLBAR_MAX_THUMB_PX,
        }
    }
}

/// Installs Ecclesia's global bounded-thumb scrollbar across all `scroll()`, `list()`, and
/// `editor()` views in the current NSH window.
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
            .track_width_px(cfg.track_width_px)
            .min_thumb_px(cfg.min_thumb_px)
            .max_thumb_px(cfg.max_thumb_px)
            .into_element(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DragState {
    from_offset: f32,
    dragging: bool,
}

#[derive(Debug, Clone, PartialEq, Props)]
struct EcclesiaBoundedScrollbarProps {
    target: nsh_core::NodeId,
    #[prop(default)]
    horizontal: bool,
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
    let track_w = props.track_width_px;
    let min_thumb = props.min_thumb_px;
    let max_thumb = props.max_thumb_px;

    let metrics: Signal<Option<ScrollEvent>> = signal(None);
    let rail: Signal<f32> = signal(0.0);
    let rail_origin = stored(Point::<Points>::default());
    let drag: Signal<Option<DragState>> = signal(None);
    let hovered = signal(false);

    watch_scroll(
        move || Some(target),
        move |e: &ScrollEvent| {
            let mut next = *e;
            if let Some(prev) = metrics.get_untracked()
                && drag.get_untracked().is_some_and(|d| d.dragging)
            {
                match axis {
                    Axis::Horizontal => next.offset.x = prev.offset.x,
                    Axis::Vertical => next.offset.y = prev.offset.y,
                }
            }
            metrics.set(Some(next));
        },
    );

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
        if r <= 0.0 || view <= 0.0 || content <= view + 1.0 {
            return 0.0;
        }
        let max_cap = max_thumb.min((r * SCROLLBAR_MAX_RAIL_FRACTION).max(24.0));
        let min_cap = min_thumb.min(max_cap);
        (r * view / content.max(1.0)).clamp(min_cap, max_cap)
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

    let press_thumb = move || {
        let from = untracked(along).map_or(0.0, |(_, _, o)| o);
        let max_scroll = untracked(range);
        drag.set(Some(DragState {
            from_offset: from.clamp(0.0, max_scroll),
            dragging: true,
        }));
    };

    let press_track = move |at: Point<Points>| {
        let along_pt = at.along(axis).0 - rail_origin.get().along(axis).0;
        let t_len = untracked(thumb_len);
        let next_offset = offset_for_thumb_pos(along_pt - t_len * 0.5);
        drag.set(Some(DragState {
            from_offset: next_offset,
            dragging: false,
        }));
        scroll_to_offset(next_offset, true);
    };

    let drag_by = move |delta: f32| {
        let Some(mut d) = drag.get_untracked() else {
            return;
        };
        if !d.dragging {
            d.dragging = true;
            drag.set(Some(d));
        }
        let (travel, max_scroll) = untracked(|| ((rail.get() - thumb_len()).max(0.0), range()));
        if travel <= 0.0 || max_scroll <= 0.0 {
            return;
        }
        let next_offset = (d.from_offset + delta * max_scroll / travel).clamp(0.0, max_scroll);
        scroll_to_offset(next_offset, false);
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

    let thumb_pill = view()
        .flex_1()
        .rounded(px(999.0))
        .bg(move || {
            if drag.get().is_some() {
                theme().foreground.opacity(0.75)
            } else if hovered.get() {
                theme().foreground.opacity(0.55)
            } else {
                theme().foreground.opacity(0.36)
            }
        })
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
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
        .pointer_events(move || {
            if scrolls() {
                PointerEvents::BoxNone
            } else {
                PointerEvents::None
            }
        })
        .child(thumb_pill);

    let rail_view = view()
        .flex_1()
        .map(|v| match axis {
            Axis::Vertical => v.flex_col(),
            Axis::Horizontal => v.flex_row(),
        })
        .pointer_events(move || {
            if scrolls() {
                PointerEvents::BoxNone
            } else {
                PointerEvents::None
            }
        })
        .on_layout(move |frame: &Bounds<Points>| {
            rail_origin.replace(frame.origin);
            rail.set(frame.size.along(axis).0);
        })
        .child(holder);

    let track = view()
        .absolute()
        .overflow_hidden()
        .p(px(2.0))
        .map(|v| match axis {
            Axis::Vertical => v
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(track_w))
                .flex_col()
                .border_l_1()
                .border_color(move || theme().border.opacity(0.5))
                .label("Vertical scrollbar"),
            Axis::Horizontal => v
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(track_w))
                .flex_row()
                .border_t_1()
                .border_color(move || theme().border.opacity(0.5))
                .label("Horizontal scrollbar"),
        })
        .bg(move || theme().sidebar.opacity(0.60))
        .opacity(move || if scrolls() { 1.0_f32 } else { 0.0_f32 })
        .pointer_events(visible_pe)
        .claim_touches(TouchClaim::on_start().ask(|req: &ClaimRequest| req.claim()))
        .keep_touches(true)
        .on_responder_grant(move |e: &ResponderEvent| press_track(e.location))
        .on_responder_move(move |e: &ResponderEvent| drag_by(e.gesture.delta.along(axis).0))
        .on_responder_release(move |_: &ResponderEvent| release())
        .on_responder_terminate(move |_: &ResponderEvent| release())
        .child(rail_view);

    view().pointer_events(PointerEvents::BoxNone).child(track)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_length_is_bounded_to_three_to_four_cm_and_never_excessively_long() {
        // Non-overflowing content: hidden (0 px).
        assert_eq!(compute_bounded_thumb_length(800.0, 800.0, 800.0), 0.0);
        assert_eq!(compute_bounded_thumb_length(800.0, 800.0, 600.0), 0.0);

        // Short file (1.2x viewport): previously became ~667 px (~18 cm); now capped at 148 px (~3.9 cm)!
        let short_thumb = compute_bounded_thumb_length(800.0, 800.0, 960.0);
        assert!(
            (104.0..=148.0).contains(&short_thumb),
            "short file thumb must stay 3-4 cm (104-148 px), got {short_thumb}"
        );

        // 2-page Typst doc: also capped cleanly at <= 148 px.
        let two_page = compute_bounded_thumb_length(800.0, 760.0, 1500.0);
        assert!(
            (104.0..=148.0).contains(&two_page),
            "2-page thumb must stay 3-4 cm, got {two_page}"
        );

        // 147-page Typst doc (~90,000 px): floored at 104 px (~2.75 cm) so always easy to grab!
        let long_doc = compute_bounded_thumb_length(800.0, 760.0, 90_000.0);
        assert!(
            (104.0..=148.0).contains(&long_doc),
            "147-page thumb must stay >= 104 px, got {long_doc}"
        );

        // Very short panel (200 px tall): never exceeds 45% of rail (90 px).
        let short_panel = compute_bounded_thumb_length(200.0, 200.0, 600.0);
        assert!(
            (24.0..=90.0).contains(&short_panel),
            "short panel thumb must fit <= 45% of rail, got {short_panel}"
        );
    }
}
