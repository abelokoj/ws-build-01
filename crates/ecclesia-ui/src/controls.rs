//! Reusable styled NSH controls wrapping `nsh_base` (`DESIGN.md` §4).
//!
//! Feature views import these controls rather than styling raw `nsh_base` primitives directly.

use nsh_base::{TooltipElement, button, input, theme, tooltip};
use nsh_core::element::{AdaptiveColor, BorderCurve, ClaimRequest, Spring, TouchClaim, View};
use nsh_core::prelude::*;

use crate::icons::{Icon, icon_view_tinted};

/// Desktop pill switch width in points (modeled on `nsh-src/examples/gallery-rs` `Toggle`).
pub const SWITCH_WIDTH_PX: f32 = 38.0;
/// Desktop pill switch height in points.
pub const SWITCH_HEIGHT_PX: f32 = 22.0;
/// Circular sliding switch thumb diameter in points.
pub const SWITCH_THUMB_PX: f32 = 16.0;
/// Horizontal thumb travel distance in points (`width - padding*2 - thumb`).
pub const SWITCH_TRAVEL_PX: f32 = 16.0;
/// Shared spring physics for sliding switch thumbs (`nsh-src/examples/gallery-rs` settle preset).
pub const SWITCH_SPRING: Spring = Spring {
    stiffness: 340.0,
    damping: 30.0,
    mass: 1.0,
    velocity: None,
    frame_rate: None,
};

/// Renders a styled hover/focus tooltip bubble at `placement` beside an icon or control,
/// matching `EcclesiaPDF`'s crisp popover tooltip design.
#[must_use]
pub fn placed_tooltip(label: impl Into<SharedString>, placement: Placement) -> TooltipElement {
    let label = label.into();
    tooltip()
        .placement(placement)
        .delay(180.0)
        .offset(px(6.0))
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_md()
        .child(
            text(label)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().popover_foreground),
        )
}

/// Renders a styled hover/focus tooltip below a top toolbar icon or button.
#[must_use]
pub fn bar_tooltip(label: impl Into<SharedString>) -> TooltipElement {
    placed_tooltip(label, Placement::Bottom)
}

/// Renders a styled hover/focus tooltip to the right of a left-rail icon button.
#[must_use]
pub fn right_tooltip(label: impl Into<SharedString>) -> TooltipElement {
    placed_tooltip(label, Placement::Right)
}

/// Renders a styled hover/focus tooltip above a bottom status-bar pill or drawer control.
#[must_use]
pub fn top_tooltip(label: impl Into<SharedString>) -> TooltipElement {
    placed_tooltip(label, Placement::Top)
}

/// Windows-style red hover background (`#E81123`) used by every close/cancel (`×`) button across
/// tabs, windows, panes, drawers, bars, and popups (matching `EcclesiaPDF`).
#[must_use]
pub fn close_hover_red() -> Hsla {
    Hsla::parse_hex("#e81123").expect("valid static hex color")
}

/// Crisp white foreground color rendered over [`close_hover_red`] when hovering a close button.
#[must_use]
pub fn close_hover_fg() -> AdaptiveColor {
    Hsla::parse_hex("#ffffff")
        .expect("valid static hex color")
        .into()
}

/// Renders a crisp SVG close (`×`) button whose background turns red (`#E81123`) with a white
/// glyph immediately on hover and displays a descriptive hover tooltip.
pub fn close_x_button(
    label: impl Into<SharedString>,
    box_size: f32,
    icon_size: f32,
    radius: f32,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label = label.into();
    let hovered = signal(false);
    button()
        .accessibility_label(label.clone())
        .tooltip(bar_tooltip(label))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .w(px(box_size))
        .h(px(box_size))
        .flex_shrink(0.0)
        .rounded(px(radius))
        .items_center()
        .justify_center()
        .hover(|s| s.bg(close_hover_red))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_tinted(Icon::Close, icon_size, move || {
            if hovered.get() {
                close_hover_fg()
            } else {
                theme().muted_foreground
            }
        }))
}

/// Renders a labeled close/cancel button (e.g. `"Close"`, `"Cancel"`, `"Esc"`) whose background
/// turns red (`#E81123`) with crisp white text immediately on hover.
pub fn close_action_button(
    label: impl Into<SharedString>,
    tooltip_text: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label = label.into();
    let tip = tooltip_text.into();
    let hovered = signal(false);
    button()
        .accessibility_label(tip.clone())
        .tooltip(bar_tooltip(tip))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.75)
        .hover(|s| s.bg(close_hover_red))
        .active(|s| s.opacity(0.85))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(text(label).text_xs().text_color(move || {
            if hovered.get() {
                close_hover_fg()
            } else {
                theme().foreground
            }
        }))
}

/// Draggable left/right vertical pane splitter (`Cursor::ColResize`) with touch-capture pointer
/// dragging so rapid horizontal resizing stays smoothly locked across the entire window.
pub fn vertical_resize_handle(
    test_id: &'static str,
    tooltip_label: &'static str,
    on_drag_start: impl Fn() + 'static,
    on_drag_delta_x: impl Fn(f32) + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    let dragging = signal(false);
    view()
        .test_id(test_id)
        .tooltip(bar_tooltip(tooltip_label))
        .w(px(6.0))
        .flex_shrink(0.0)
        .cursor(Cursor::ColResize)
        .items_center()
        .justify_center()
        .bg(move || {
            if dragging.get() {
                theme().primary.opacity(0.24)
            } else if hovered.get() {
                theme().primary.opacity(0.14)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .claim_touches(TouchClaim::on_start().ask(|req: &ClaimRequest| req.claim()))
        .keep_touches(true)
        .on_responder_grant(move |_: &ResponderEvent| {
            dragging.set(true);
            on_drag_start();
        })
        .on_responder_move(move |e: &ResponderEvent| {
            if dragging.get_untracked() {
                on_drag_delta_x(e.gesture.delta.x.0);
            }
        })
        .on_responder_release(move |_: &ResponderEvent| dragging.set(false))
        .on_responder_terminate(move |_: &ResponderEvent| dragging.set(false))
        .child(
            view()
                .w(move || {
                    if dragging.get() || hovered.get() {
                        px(2.0)
                    } else {
                        px(1.0)
                    }
                })
                .h_full()
                .bg(move || {
                    if dragging.get() || hovered.get() {
                        theme().primary
                    } else {
                        theme().border
                    }
                }),
        )
}

/// Semantic visual variants for Ecclesia buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Filled primary action button.
    Primary,
    /// Subtle surface button for secondary toolbar actions.
    Secondary,
    /// Transparent ghost button with hover wash.
    Ghost,
}

/// Styled push button wrapping `nsh_base::button` with keyboard focus ring and press feedback.
pub fn action_button(
    label: impl IntoReactive<SharedString>,
    variant: ButtonVariant,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let base = button()
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px(px(11.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.75)
        .border_curve(BorderCurve::Continuous)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.85))
        .disabled_style(|s| s.opacity(0.45));

    match variant {
        ButtonVariant::Primary => base
            .bg(move || theme().primary)
            .hover(|s| s.opacity(0.92))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().primary_foreground),
            ),
        ButtonVariant::Secondary => base
            .bg(move || theme().secondary)
            .border_1()
            .border_color(move || theme().border)
            .hover(|s| s.bg(move || theme().accent))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().secondary_foreground),
            ),
        ButtonVariant::Ghost => base
            .hover(|s| s.bg(move || theme().accent))
            .child(text(label).text_xs().text_color(move || theme().foreground)),
    }
}

/// Styled push button with a descriptive hover tooltip.
pub fn action_button_with_tooltip(
    label: impl IntoReactive<SharedString>,
    tooltip_text: impl Into<SharedString>,
    variant: ButtonVariant,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let base = button()
        .tooltip(bar_tooltip(tooltip_text))
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px(px(11.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.75)
        .border_curve(BorderCurve::Continuous)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.85))
        .disabled_style(|s| s.opacity(0.45));

    match variant {
        ButtonVariant::Primary => base
            .bg(move || theme().primary)
            .hover(|s| s.opacity(0.92))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().primary_foreground),
            ),
        ButtonVariant::Secondary => base
            .bg(move || theme().secondary)
            .border_1()
            .border_color(move || theme().border)
            .hover(|s| s.bg(move || theme().accent))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().secondary_foreground),
            ),
        ButtonVariant::Ghost => base
            .hover(|s| s.bg(move || theme().accent))
            .child(text(label).text_xs().text_color(move || theme().foreground)),
    }
}

/// Full-width, left-aligned sidebar list/action button for side panels and file lists.
pub fn sidebar_button(
    label: impl IntoReactive<SharedString>,
    variant: ButtonVariant,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let base = button()
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .w_full()
        .min_h(px(28.0))
        .px(px(9.0))
        .py(px(5.0))
        .flex_row()
        .items_center()
        .justify_start()
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.85))
        .disabled_style(|s| s.opacity(0.45));

    match variant {
        ButtonVariant::Primary => base
            .bg(move || theme().primary)
            .hover(|s| s.opacity(0.92))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_left()
                    .text_color(move || theme().primary_foreground),
            ),
        ButtonVariant::Secondary => base
            .bg(move || theme().card)
            .border_1()
            .border_color(move || theme().border)
            .hover(|s| s.bg(move || theme().accent))
            .child(
                text(label)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_left()
                    .text_color(move || theme().foreground),
            ),
        ButtonVariant::Ghost => base.hover(|s| s.bg(move || theme().accent)).child(
            text(label)
                .text_xs()
                .text_left()
                .text_color(move || theme().foreground),
        ),
    }
}

/// Accessible icon-only button for the thin left rail, title bar, and toolbars.
pub fn rail_icon_button(
    icon: Icon,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let is_close = icon == Icon::Close;
    let hovered = signal(false);
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .tooltip(right_tooltip(a11y_label))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .cursor(Cursor::Pointer)
        .selected(selected)
        .w(px(34.0))
        .h(px(34.0))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.6)
        .hover(move |s| {
            if is_close {
                s.bg(close_hover_red)
            } else {
                s.bg(move || theme().sidebar_accent)
            }
        })
        .selected_style(|s| s.bg(move || theme().sidebar_accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_tinted(icon, 20.0, move || {
            if is_close && hovered.get() {
                close_hover_fg()
            } else {
                theme().foreground
            }
        }))
}

/// Accessible icon-only button whose icon and hit-target box scale reactively with `icon_size_px`,
/// matching EcclesiaPDF's normalized toolbar button geometry.
pub fn rail_icon_button_sized(
    icon: Icon,
    icon_size_px: impl Fn() -> f32 + Copy + 'static,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let is_close = icon == Icon::Close;
    let hovered = signal(false);
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .tooltip(right_tooltip(a11y_label))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .cursor(Cursor::Pointer)
        .selected(selected)
        .w(move || px((icon_size_px() + 12.0).clamp(30.0, 46.0)))
        .h(move || px((icon_size_px() + 12.0).clamp(30.0, 46.0)))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.6)
        .hover(move |s| {
            if is_close {
                s.bg(close_hover_red)
            } else {
                s.bg(move || theme().sidebar_accent)
            }
        })
        .selected_style(|s| s.bg(move || theme().sidebar_accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            svg(icon.data_uri("currentColor"))
                .w(move || px(icon_size_px()))
                .h(move || px(icon_size_px()))
                .text_color(move || {
                    if is_close && hovered.get() {
                        close_hover_fg()
                    } else {
                        theme().foreground
                    }
                }),
        )
}

/// Compact normalized toolbar icon button for unified single-row strips (such as the top
/// breadcrumbs / preview toolbar row `(8)` & `(9)`), preserving optical alignment at 30px height.
pub fn compact_toolbar_icon_button(
    icon: Icon,
    icon_size_px: impl Fn() -> f32 + Copy + 'static,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let clamped_icon = move || icon_size_px().clamp(14.0, 32.0);
    let is_close = icon == Icon::Close;
    let hovered = signal(false);
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .tooltip(bar_tooltip(a11y_label))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .cursor(Cursor::Pointer)
        .selected(selected)
        .w(move || px((clamped_icon() + 10.0).clamp(28.0, 42.0)))
        .h(move || px((clamped_icon() + 10.0).clamp(30.0, 42.0)))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.55)
        .hover(move |s| {
            if is_close {
                s.bg(close_hover_red)
            } else {
                s.bg(move || theme().sidebar_accent)
            }
        })
        .selected_style(|s| s.bg(move || theme().sidebar_accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            svg(icon.data_uri("currentColor"))
                .w(move || px(clamped_icon()))
                .h(move || px(clamped_icon()))
                .text_color(move || {
                    if is_close && hovered.get() {
                        close_hover_fg()
                    } else {
                        theme().foreground
                    }
                }),
        )
}

/// Compact pill badge used for tab counts, workspace badges, and status bar metrics.
pub fn pill_badge(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(move || theme().radius * 0.5)
        .bg(move || theme().muted)
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// Clickable status bar pill button with accessible label and hover wash.
pub fn status_pill(
    label: impl IntoReactive<SharedString>,
    a11y_label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .tooltip(top_tooltip(a11y_label))
        .cursor(Cursor::Pointer)
        .px(px(6.0))
        .py(px(2.0))
        .rounded(move || theme().radius * 0.5)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.85))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// Keyboard shortcut hint keycap used in Quick Commands and menus.
pub fn keycap(keys: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .child(
            text(keys)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// Single-line bordered input field styled for sidebars, settings, and forms (`auto_focus = false`).
pub fn search_input(
    placeholder: &'static str,
    value: Signal<String>,
    on_submit: impl Fn(&str) + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .h(px(32.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().input)
        .focus_within(|s| s.border_color(move || theme().primary))
        .flex_row()
        .items_center()
        .child(
            input()
                .value(move || value.get())
                .on_change(move |next: &str| value.set(next.to_owned()))
                .on_submit(on_submit)
                .placeholder(placeholder)
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .auto_focus(false)
                .flex_1()
                .min_w(px(0.0))
                .h(px(30.0))
                .px(px(2.0))
                .text_xs()
                .text_color(move || theme().foreground),
        )
}

/// Single-line search field styled for Quick Commands and modals with explicit `auto_focus`.
pub fn search_input_with_focus(
    placeholder: &'static str,
    value: Signal<String>,
    auto_focus: bool,
    on_submit: impl Fn(&str) + 'static,
) -> impl IntoElement {
    input()
        .value(move || value.get())
        .on_change(move |next: &str| value.set(next.to_owned()))
        .on_submit(on_submit)
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().primary))
        .auto_focus(auto_focus)
        .flex_1()
        .h(px(36.0))
        .px(px(12.0))
        .text_sm()
        .text_color(move || theme().foreground)
}

/// VS Code-inspired search input with a leading magnifying-glass icon, focus-within primary ring,
/// continuous corners, and an inline red-on-hover clear button whenever the query is non-empty.
pub fn search_input_with_clear(
    placeholder: &'static str,
    value: Signal<String>,
    on_submit: impl Fn(&str) + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .h(px(32.0))
        .px(px(9.0))
        .gap(px(6.0))
        .rounded(px(8.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().input)
        .focus_within(|s| s.border_color(move || theme().primary))
        .flex_row()
        .items_center()
        .child(icon_view_tinted(Icon::Search, 13.0, move || {
            theme().muted_foreground
        }))
        .child(
            input()
                .value(move || value.get())
                .on_change(move |next: &str| value.set(next.to_owned()))
                .on_submit(on_submit)
                .placeholder(placeholder)
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .auto_focus(false)
                .flex_1()
                .min_w(px(0.0))
                .h(px(28.0))
                .text_xs()
                .text_color(move || theme().foreground),
        )
        .child(when(
            move || !value.with(String::is_empty),
            move || {
                close_x_button("Clear Search", 18.0, 10.0, 4.0, move || {
                    value.set(String::new());
                })
            },
        ))
}

/// Native spring-animated desktop pill switch modeled on `nsh-src/examples/gallery-rs` `Toggle`.
///
/// Slides a crisp circular thumb across the track using [`SWITCH_SPRING`] (snapping immediately
/// when `reduce_motion()` is active), preserves full keyboard & screen-reader semantics via
/// `nsh_base::button` + `selected`, and supports an optional `test_id`.
pub fn toggle_switch(
    test_id: Option<&'static str>,
    a11y_label: &'static str,
    checked: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let thumb_pos = animated_value(if checked.get_untracked() { 1.0 } else { 0.0 });
    let last_state = stored(checked.get_untracked());
    effect(move || {
        let is_on = checked.get();
        if last_state.replace(is_on) != is_on {
            let target = if is_on { 1.0 } else { 0.0 };
            if reduce_motion() {
                thumb_pos.set(target);
            } else {
                thumb_pos.spring(target, SWITCH_SPRING);
            }
        }
    });

    let mut switch_btn = button()
        .accessibility_label(a11y_label)
        .selected(move || checked.get())
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .w(px(SWITCH_WIDTH_PX))
        .h(px(SWITCH_HEIGHT_PX))
        .p(px(2.0))
        .flex_shrink(0.0)
        .flex_row()
        .items_center()
        .justify_start()
        .rounded(px(SWITCH_HEIGHT_PX * 0.5))
        .border_curve(BorderCurve::Continuous)
        .border_1()
        .border_color(move || {
            if checked.get() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if checked.get() {
                theme().primary
            } else {
                theme().muted
            }
        })
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w(px(SWITCH_THUMB_PX))
                .h(px(SWITCH_THUMB_PX))
                .rounded_full()
                .bg(move || {
                    if checked.get() {
                        theme().primary_foreground
                    } else {
                        theme().background
                    }
                })
                .border_1()
                .border_color(move || {
                    if checked.get() {
                        AdaptiveColor::TRANSPARENT
                    } else {
                        theme().border
                    }
                })
                .shadow_sm()
                .bind_translate_x(&thumb_pos.interpolate(&[0.0, 1.0], &[0.0, SWITCH_TRAVEL_PX])),
        );
    if let Some(id) = test_id {
        switch_btn = switch_btn.test_id(id);
    }
    switch_btn
}

/// Crisp vertical left accent indicator pill (`3px` wide) modeled on VS Code's Activity Bar /
/// Explorer active row and `nsh-src/examples/gallery-rs` `shell.rs`.
pub fn left_accent_bar(
    active: impl Fn() -> bool + Copy + 'static,
    height_px: f32,
) -> impl IntoElement {
    view()
        .w(px(3.0))
        .h(px(height_px))
        .flex_shrink(0.0)
        .rounded(px(1.5))
        .bg(move || theme().primary)
        .opacity(move || if active() { 1.0_f32 } else { 0.0_f32 })
}

/// Elevated grouped surface card (`theme().card`, continuous 10px corners, crisp 1px border)
/// providing clean visual hierarchy for Settings groups and sidebar panel sections.
#[must_use]
pub fn surface_card() -> View {
    view()
        .w_full()
        .flex_col()
        .rounded(px(10.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_hover_palette_matches_windows_red_spec() {
        let red = close_hover_red();
        // `#E81123` has hue near 355deg (~0.986), high saturation, mid lightness, full alpha.
        assert!((red.a - 1.0).abs() < f32::EPSILON);
        assert!(red.s > 0.80, "expected vivid red saturation, got {}", red.s);
        assert!(
            red.l > 0.40 && red.l < 0.60,
            "expected readable red lightness, got {}",
            red.l
        );
        // Ensure `close_hover_fg()` parses cleanly as crisp white.
        let _fg = close_hover_fg();
    }

    #[test]
    fn toggle_switch_geometry_keeps_thumb_centered_within_track() {
        // 1px border on each side + 2px horizontal padding on each side = 6px total inset.
        const {
            let inner_track = SWITCH_WIDTH_PX - 2.0 - 4.0;
            assert!((inner_track - SWITCH_THUMB_PX - SWITCH_TRAVEL_PX).abs() < f32::EPSILON);
            assert!(SWITCH_HEIGHT_PX >= SWITCH_THUMB_PX + 6.0);
        }
    }
}
