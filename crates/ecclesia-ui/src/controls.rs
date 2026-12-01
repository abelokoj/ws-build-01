//! Reusable styled NSH controls wrapping `nsh_base` (`DESIGN.md` §4).
//!
//! Feature views import these controls rather than styling raw `nsh_base` primitives directly.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::icons::{Icon, icon_view, icon_view_sized};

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
        .h(px(28.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.75)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.85))
        .disabled_style(|s| s.opacity(0.45));

    match variant {
        ButtonVariant::Primary => base.bg(move || theme().primary).child(
            text(label)
                .text_xs()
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
        .w_full()
        .min_h(px(28.0))
        .px(px(8.0))
        .py(px(4.0))
        .flex_row()
        .items_center()
        .justify_start()
        .rounded(move || theme().radius * 0.75)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.opacity(0.85))
        .disabled_style(|s| s.opacity(0.45));

    match variant {
        ButtonVariant::Primary => base.bg(move || theme().primary).child(
            text(label)
                .text_xs()
                .text_left()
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
                    .text_left()
                    .text_color(move || theme().secondary_foreground),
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
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .selected(selected)
        .w(px(28.0))
        .h(px(28.0))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.6)
        .hover(|s| s.bg(move || theme().sidebar_accent))
        .selected_style(|s| s.bg(move || theme().sidebar_accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view(icon, 16.0))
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
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .selected(selected)
        .w(move || px((icon_size_px() + 10.0).max(24.0)))
        .h(move || px((icon_size_px() + 10.0).max(24.0)))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.6)
        .hover(|s| s.bg(move || theme().sidebar_accent))
        .selected_style(|s| s.bg(move || theme().sidebar_accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_sized(icon, icon_size_px))
}

/// Compact normalized toolbar icon button for unified single-row strips (such as the top
/// breadcrumbs / preview toolbar row `(8)` & `(9)`), preserving optical alignment at 24px height.
pub fn compact_toolbar_icon_button(
    icon: Icon,
    icon_size_px: impl Fn() -> f32 + Copy + 'static,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let clamped_icon = move || icon_size_px().clamp(12.0, 20.0);
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .selected(selected)
        .w(move || px((clamped_icon() + 8.0).clamp(22.0, 26.0)))
        .h(px(24.0))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius * 0.55)
        .hover(|s| s.bg(move || theme().sidebar_accent))
        .selected_style(|s| s.bg(move || theme().sidebar_accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_sized(icon, clamped_icon))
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

/// Single-line search field styled for passive side panel filters (`auto_focus = false`).
pub fn search_input(
    placeholder: &'static str,
    value: Signal<String>,
    on_submit: impl Fn(&str) + 'static,
) -> impl IntoElement {
    search_input_with_focus(placeholder, value, false, on_submit)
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
