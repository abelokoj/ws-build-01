//! Shared NSH Full Color Picker ported from `EcclesiaPDF` (`color_picker_ui.rs`):
//! 2D saturation/brightness [`color_area`], rainbow Hue [`color_slider`], optional
//! Alpha/Opacity [`color_slider`] with checkerboard track, `HEX / RGB / HSL / HSB` mode tabs
//! with live [`color_swatch`] preview and [`color_field`] inputs, plus an optional footer slot
//! for curated preset swatches.
//!
//! NSH's [`color_picker`] primitives are headless (no built-in track height or thumb dimensions),
//! so centralizing their styling here matches `EcclesiaPDF`'s exact visual polish across every
//! color picker surface in Ecclesia Editor.

#![forbid(unsafe_code)]

use nsh_base::{
    ColorChannel, ColorFormat, ColorPickerEvent, ColorSpace, button, color_area, color_field,
    color_picker, color_slider, color_swatch, theme,
};
use nsh_core::color::{rgb, white};
use nsh_core::element::AdaptiveColor;
use nsh_core::prelude::*;

/// Input mode tabs shown in the shared NSH Full Color Picker (`EcclesiaPDF` parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpaceTab {
    Hex,
    Rgb,
    Hsl,
    Hsb,
}

impl SpaceTab {
    const ALL: [Self; 4] = [Self::Hex, Self::Rgb, Self::Hsl, Self::Hsb];

    const fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
            Self::Hsb => "HSB",
        }
    }
}

/// Visual options for [`nsh_full_picker`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct FullPickerConfig {
    /// Height of the 2D saturation x brightness area in DIPs.
    pub area_height: f32,
    /// Whether to include the Alpha / Opacity slider and percentage readout.
    pub show_alpha: bool,
}

impl Default for FullPickerConfig {
    fn default() -> Self {
        Self {
            area_height: 136.0,
            show_alpha: true,
        }
    }
}

/// Converts 8-bit `(r, g, b, a)` channels to [`Hsla`].
#[must_use]
pub(crate) fn hsla_from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Hsla {
    let packed = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
    Hsla::from(rgb(packed)).alpha((f32::from(a) / 255.0).clamp(0.0, 1.0))
}

/// Converts an [`Hsla`] value to 8-bit `(r, g, b, a)` channels.
#[must_use]
pub(crate) fn rgba8_from_hsla(color: Hsla) -> (u8, u8, u8, u8) {
    let rgba = Rgba::from(color);
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (ch(rgba.r), ch(rgba.g), ch(rgba.b), ch(rgba.a))
}

/// Renders the shared `EcclesiaPDF` NSH Full Color Picker:
/// - Styled 2D `ColorArea` (saturation x brightness) with a live circular thumb
/// - Styled rainbow Hue `ColorSlider` with a live circular thumb
/// - Optional Alpha/Opacity `ColorSlider` with checkerboard backdrop
/// - `HEX / RGB / HSL / HSB` mode tabs + live preview `ColorSwatch` + `ColorField` inputs
/// - Optional `extra` footer placed inside the `ColorPicker` context (so `color_swatch()` presets
///   automatically update the picker on click).
pub(crate) fn nsh_full_picker<F>(
    config: FullPickerConfig,
    value: impl Fn() -> Hsla + Copy + 'static,
    on_change: impl Fn(Hsla) + Copy + 'static,
    extra: F,
) -> impl IntoElement
where
    F: FnOnce() -> AnyElement,
{
    let active_tab = signal(SpaceTab::Hex);
    let show_alpha = config.show_alpha;

    let tabs = SpaceTab::ALL.into_iter().fold(
        view()
            .flex_row()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(8.0))
            .bg(move || theme().muted)
            .border_1()
            .border_color(move || theme().border),
        |row, tab| {
            let selected = move || active_tab.get() == tab;
            let hovered = signal(false);
            row.child(
                button()
                    .accessibility_label(tab.label())
                    .selected(selected)
                    .cursor(Cursor::Pointer)
                    .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                    .on_press(move || active_tab.set(tab))
                    .flex_1()
                    .h(px(24.0))
                    .px_2()
                    .rounded(px(6.0))
                    .items_center()
                    .justify_center()
                    .bg(move || {
                        if selected() {
                            theme().background
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .hover(move |s| {
                        s.bg(move || {
                            if selected() {
                                theme().background
                            } else {
                                theme().accent
                            }
                        })
                    })
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(tab.label())
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || {
                                if selected() {
                                    theme().foreground
                                } else if hovered.get() {
                                    theme().accent_foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    ),
            )
        },
    );

    let fields = dynamic(move || {
        let preview = color_swatch()
            .accessibility_label("Active Color Preview")
            .size(px(30.0))
            .flex_shrink_0()
            .rounded(px(7.0))
            .border_1()
            .border_color(move || theme().border)
            .checkerboard_color(Some(Hsla::from(rgb(0x888888)).alpha(0.35)))
            .checkerboard_size(px(4.0));

        let mut row = view().flex_row().items_end().gap(px(6.0)).child(preview);

        match active_tab.get() {
            SpaceTab::Hex => {
                row = row.child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(field_caption("HEX"))
                        .child(
                            color_field()
                                .test_id("color-picker-hex-input")
                                .format(ColorFormat::Hex)
                                .accessibility_label("Hex Color")
                                .w_full()
                                .h(px(30.0))
                                .px_2()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(move || theme().input)
                                .focus(|s| s.border_color(move || theme().ring))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .bg(move || theme().background)
                                .text_size(px(12.5))
                                .text_color(move || theme().foreground),
                        ),
                );
                if show_alpha {
                    row = row.child(
                        view()
                            .h(px(30.0))
                            .px(px(4.0))
                            .items_center()
                            .justify_center()
                            .child(
                                text(move || {
                                    let pct = (value().a.clamp(0.0, 1.0) * 100.0).round() as u32;
                                    format!("{pct}%")
                                })
                                .text_size(px(12.0))
                                .tabular_nums()
                                .text_color(move || theme().muted_foreground),
                            ),
                    );
                }
            }
            SpaceTab::Rgb => {
                row = row
                    .child(channel_input("R", ColorSpace::Rgb, ColorChannel::Red))
                    .child(channel_input("G", ColorSpace::Rgb, ColorChannel::Green))
                    .child(channel_input("B", ColorSpace::Rgb, ColorChannel::Blue));
                if show_alpha {
                    row = row.child(channel_input("A%", ColorSpace::Rgb, ColorChannel::Alpha));
                }
            }
            SpaceTab::Hsl => {
                row = row
                    .child(channel_input("H", ColorSpace::Hsl, ColorChannel::Hue))
                    .child(channel_input(
                        "S",
                        ColorSpace::Hsl,
                        ColorChannel::Saturation,
                    ))
                    .child(channel_input("L", ColorSpace::Hsl, ColorChannel::Lightness));
                if show_alpha {
                    row = row.child(channel_input("A%", ColorSpace::Hsl, ColorChannel::Alpha));
                }
            }
            SpaceTab::Hsb => {
                row = row
                    .child(channel_input("H", ColorSpace::Hsb, ColorChannel::Hue))
                    .child(channel_input(
                        "S",
                        ColorSpace::Hsb,
                        ColorChannel::Saturation,
                    ))
                    .child(channel_input(
                        "B",
                        ColorSpace::Hsb,
                        ColorChannel::Brightness,
                    ));
                if show_alpha {
                    row = row.child(channel_input("A%", ColorSpace::Hsb, ColorChannel::Alpha));
                }
            }
        }
        row
    });

    let mut content = view()
        .w_full()
        .flex_col()
        .gap_2p5()
        .child(
            color_area()
                .test_id("color-picker-area")
                .accessibility_label("Color Saturation and Brightness Area")
                .w_full()
                .h(px(config.area_height))
                .panel_style(|s| {
                    s.rounded(px(8.0))
                        .border_1()
                        .border_color(move || theme().border)
                })
                .thumb_style(|s| {
                    s.size(px(16.0))
                        .rounded_full()
                        .border_2()
                        .border_color(AdaptiveColor::from(white()))
                        .shadow_sm()
                })
                .fill_thumb(true),
        )
        .child(styled_slider(ColorChannel::Hue, "Hue", false));

    if show_alpha {
        content = content.child(styled_slider(ColorChannel::Alpha, "Opacity", true));
    }

    content = content.child(tabs).child(fields).child(extra());

    color_picker()
        .value(move || Some(value()))
        .on_change(move |event: &ColorPickerEvent| {
            if let ColorPickerEvent::Change(next, _) = event {
                on_change(*next);
            }
        })
        .child(content)
}

/// Styled NSH [`color_slider`] with a visible 12 DIP rounded track and 18 DIP white-ringed thumb.
fn styled_slider(
    channel: ColorChannel,
    label: &'static str,
    checkerboard: bool,
) -> impl IntoElement {
    let slider = color_slider()
        .color_space(ColorSpace::Hsb)
        .channel(channel)
        .accessibility_label(label)
        .w_full()
        .h(px(22.0))
        .px(px(9.0))
        .justify_center()
        .track_style(|s| {
            s.w_full()
                .h(px(12.0))
                .rounded_full()
                .border_1()
                .border_color(move || theme().border)
        })
        .thumb_style(|s| {
            s.size(px(18.0))
                .rounded_full()
                .border_2()
                .border_color(AdaptiveColor::from(white()))
                .shadow_sm()
        })
        .fill_thumb(true);
    if checkerboard {
        slider
            .checkerboard_color(Some(Hsla::from(rgb(0x888888)).alpha(0.35)))
            .checkerboard_size(px(4.0))
    } else {
        slider
    }
}

fn field_caption(label: &'static str) -> impl IntoElement {
    text(label)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn channel_input(
    label: &'static str,
    space: ColorSpace,
    channel: ColorChannel,
) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .gap(px(2.0))
        .child(field_caption(label))
        .child(
            color_field()
                .color_space(space)
                .channel(Some(channel))
                .accessibility_label(label)
                .w_full()
                .h(px(30.0))
                .px(px(6.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(move || theme().input)
                .focus(|s| s.border_color(move || theme().ring))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .bg(move || theme().background)
                .text_size(px(12.0))
                .text_color(move || theme().foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba8_and_hsla_round_trip_accurately() {
        let samples = [
            (0, 51, 102, 255),
            (255, 0, 170, 255),
            (13, 83, 132, 204),
            (204, 204, 204, 255),
            (255, 255, 255, 128),
            (0, 0, 0, 255),
        ];
        for (r, g, b, a) in samples {
            let h = hsla_from_rgba8(r, g, b, a);
            let (r2, g2, b2, a2) = rgba8_from_hsla(h);
            assert!(
                r.abs_diff(r2) <= 1
                    && g.abs_diff(g2) <= 1
                    && b.abs_diff(b2) <= 1
                    && a.abs_diff(a2) <= 1,
                "round-trip drift for ({r},{g},{b},{a}) -> ({r2},{g2},{b2},{a2})"
            );
        }
    }
}
