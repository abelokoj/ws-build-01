//! Persistent User Settings modal for configuring system `typst` and `tinymist` binary paths,
//! preview PPI, and Markdown live preview behavior.

use ecclesia_ui::controls::{ButtonVariant, action_button, pill_badge, search_input};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::FAMILIES;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::typst_preview::TypstLiveState;

/// Renders the centered User Settings modal where users can pick UI themes (including Dracula),
/// paste paths to system `typst` and `tinymist` executables, auto-detect from `PATH`, and save
/// settings persistently.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_modal(
    family_idx: Signal<usize>,
    dark_mode: Signal<bool>,
    on_select_family: impl Fn(usize) + Copy + 'static,
    on_toggle_dark_mode: impl Fn() + Copy + 'static,
    typst_path_input: Signal<String>,
    tinymist_path_input: Signal<String>,
    typst_icon_size_px: Signal<u16>,
    live_state: Signal<TypstLiveState>,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
    on_save_and_apply: impl Fn() + Copy + 'static,
    on_auto_detect: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .absolute()
        .top(px(48.0))
        .left_0()
        .right_0()
        .items_center()
        .child(
            view()
                .w(px(540.0))
                .p_4()
                .gap_3()
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                // Header
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::Settings, 16.0))
                        .child(
                            text("Settings — Appearance, Typst & Tinymist")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground)
                                .min_w(px(0.0))
                                .flex_shrink(1.0),
                        )
                        .child(view().flex_1())
                        .child(
                            view().flex_shrink(0.0).child(action_button(
                                "Close",
                                ButtonVariant::Ghost,
                                on_close,
                            )),
                        ),
                )
                // Appearance & Theme Preset Section (includes official Dracula #282A36 / #F8F8F2 / #BD93F9)
                .child(
                    view()
                        .flex_col()
                        .gap_2()
                        .pb_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("Appearance & Theme Preset")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                )
                                .child(view().flex_1())
                                .child(pill_badge(move || {
                                    let fam = FAMILIES[family_idx.get() % FAMILIES.len()];
                                    let mode = if dark_mode.get() { "Dark" } else { "Light" };
                                    format!("{} · {}", fam.label, mode)
                                }))
                                .child(action_button(
                                    move || if dark_mode.get() { "Light Mode" } else { "Dark Mode" },
                                    ButtonVariant::Ghost,
                                    on_toggle_dark_mode,
                                )),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_1()
                                .children(FAMILIES.iter().enumerate().map(|(idx, fam)| {
                                    let is_selected = move || (family_idx.get() % FAMILIES.len()) == idx;
                                    button()
                                        .on_press(move || on_select_family(idx))
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(move || {
                                            if is_selected() {
                                                theme().primary
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || {
                                            if is_selected() {
                                                theme().primary
                                            } else {
                                                theme().secondary
                                            }
                                        })
                                        .hover(|s| s.bg(move || theme().accent))
                                        .child(
                                            text(fam.label)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || {
                                                    if is_selected() {
                                                        theme().primary_foreground
                                                    } else {
                                                        theme().secondary_foreground
                                                    }
                                                }),
                                        )
                                })),
                        )
                        .child(when(
                            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "dracula" && dark_mode.get(),
                            move || {
                                text("Dracula Palette: Background #282A36 · Foreground #F8F8F2 · Accent #BD93F9")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || FAMILIES[family_idx.get() % FAMILIES.len()].id == "material" && dark_mode.get(),
                            move || {
                                text("Material Palette: Background #212121 · Foreground #EEFFFF · Accent #80CBC4")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground)
                            },
                        )),
                )
                // Typst Path Section
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("System Typst Binary Path")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                )
                                .child(view().flex_1())
                                .child(pill_badge(move || {
                                    live_state.with(|s| {
                                        s.detected_typst.as_ref().map_or_else(
                                            || "Not Detected".to_owned(),
                                            |t| {
                                                t.version
                                                    .clone()
                                                    .unwrap_or_else(|| "Detected".to_owned())
                                            },
                                        )
                                    })
                                })),
                        )
                        .child(
                            text("Leave blank to auto-detect `typst` on system PATH, or copy & paste the full path to `typst.exe` / `typst`:")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(search_input(
                            r"Auto-detect PATH, or paste e.g. C:\Program Files\typst\typst.exe",
                            typst_path_input,
                            move |_| on_save_and_apply(),
                        ))
                        .child(
                            text(move || {
                                live_state.with(|s| {
                                    s.detected_typst.as_ref().map_or_else(
                                        || "Resolved: none".to_owned(),
                                        |t| format!("Resolved ({:?}): {}", t.source, t.path.display()),
                                    )
                                })
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                // Tinymist Path Section
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("System Tinymist Binary Path (Background Runner)")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                )
                                .child(view().flex_1())
                                .child(pill_badge(move || {
                                    live_state.with(|s| match (&s.detected_tinymist, s.tinymist_pid) {
                                        (Some(_), Some(pid)) => format!("Running (PID {pid})"),
                                        (Some(t), None) => t
                                            .version
                                            .clone()
                                            .unwrap_or_else(|| "Detected".to_owned()),
                                        (None, _) => "Not Detected".to_owned(),
                                    })
                                })),
                        )
                        .child(
                            text("Leave blank to auto-detect `tinymist` on system PATH, or copy & paste the full path so Ecclesia runs it in the background:")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(search_input(
                            r"Auto-detect PATH, or paste e.g. C:\Program Files\tinymist\tinymist.exe",
                            tinymist_path_input,
                            move |_| on_save_and_apply(),
                        ))
                        .child(
                            text(move || {
                                live_state.with(|s| {
                                    s.detected_tinymist.as_ref().map_or_else(
                                        || "Resolved: none".to_owned(),
                                        |t| format!("Resolved ({:?}): {}", t.source, t.path.display()),
                                    )
                                })
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                // Typst Icon & Math Symbol Size Section
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .pt_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("Typst Icons & Math Symbols Size")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().popover_foreground),
                                )
                                .child(view().flex_1())
                                .child(pill_badge(move || {
                                    format!("{}px", typst_icon_size_px.get())
                                })),
                        )
                        .child(
                            text("Adjust the size of math symbol icons, Typst Studio tabs, and Typst preview toolbar icons (12px–36px):")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(action_button(
                                    "Decrease (−)",
                                    ButtonVariant::Secondary,
                                    on_decrease_icon_size,
                                ))
                                .child(action_button(
                                    "Increase (+)",
                                    ButtonVariant::Secondary,
                                    on_increase_icon_size,
                                ))
                                .child(action_button(
                                    "Reset (18px)",
                                    ButtonVariant::Ghost,
                                    on_reset_icon_size,
                                )),
                        ),
                )
                // Footer Actions
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pt_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(action_button(
                            "Auto-Detect from PATH",
                            ButtonVariant::Ghost,
                            on_auto_detect,
                        ))
                        .child(view().flex_1())
                        .child(action_button(
                            "Save & Apply",
                            ButtonVariant::Primary,
                            on_save_and_apply,
                        )),
                ),
        )
}
