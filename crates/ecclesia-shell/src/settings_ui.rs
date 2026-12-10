//! Persistent User Settings modal for configuring appearance themes, system `typst` and
//! `tinymist` binary paths, icon sizing, and Typst / Smooth Scrolling experience preferences.

use ecclesia_ui::controls::{
    ButtonVariant, action_button, close_action_button, pill_badge, search_input,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::FAMILIES;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::mini_animate::{CursorMotionStyle, MotionMode, modal_enter_motion};
use crate::typst_preview::TypstLiveState;

/// Reactive toggle handles for Typst editing, inline math concealing, live preview rendering,
/// and smooth scrolling preferences exposed inside the Settings modal.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct TypstExperienceSettings {
    /// Enable smooth wheel scrolling across editor and preview panes.
    pub smooth_scrolling: Signal<bool>,
    /// Enable `mini.animate` GPU cursor trail, panel resize, and modal entrance animations.
    pub mini_animate_enabled: Signal<bool>,
    /// Active `mini.animate` cursor rendering style (`Comet`, `Path Line`, `Glow Pulse`).
    pub mini_animate_cursor_style: Signal<CursorMotionStyle>,
    /// Enable inline Typst math concealing (`typst-math` parity).
    pub math_conceal_enabled: Signal<bool>,
    /// Active inline math concealing complexity tier (`"off" | "basic" | "medium" | "complex"`).
    pub math_conceal_mode: Signal<String>,
    /// Enable smart list continuation and automatic ordered list renumbering.
    pub auto_renumber_lists: Signal<bool>,
    /// Enable Tinymist Hover Periscope inline SVG previews.
    pub hover_periscope: Signal<bool>,
    /// Preserve raster images when rendering the Typst preview in Dark Mode.
    pub preserve_images_in_dark: Signal<bool>,
    /// Opt-in Writer-mode `Ctrl+B`/`Ctrl+I`/`Ctrl+U` prose shortcuts in `.typ`/`.md`.
    pub prose_shortcuts: Signal<bool>,
    /// Auto-expand Typst math snippets while typing inside `$...$` math blocks.
    pub auto_expand_math_snippets: Signal<bool>,
    /// Remember and automatically resume the last opened workspace folder and active document.
    pub remember_last_session: Signal<bool>,
    /// Human-readable status summary of the currently remembered workspace/document.
    pub session_summary: Signal<String>,
}

/// Cycles the persisted math conceal tier (`"off"` -> `"basic"` -> `"medium"` -> `"complex"`).
fn next_math_conceal_mode(current: &str) -> &'static str {
    match current.trim().to_ascii_lowercase().as_str() {
        "off" => "basic",
        "basic" => "medium",
        "medium" => "complex",
        _ => "off",
    }
}

/// Renders a single labeled boolean toggle row inside the Typst Experience section.
fn toggle_setting_row(
    title: &'static str,
    subtitle: &'static str,
    signal: Signal<bool>,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .py(px(3.0))
        .child(
            view()
                .flex_col()
                .min_w(px(0.0))
                .flex_1()
                .child(
                    text(title)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(subtitle)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            button()
                .accessibility_label(title)
                .on_press(move || {
                    signal.update(|v| *v = !*v);
                    on_change();
                })
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(move || {
                    if signal.get() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if signal.get() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || if signal.get() { "On" } else { "Off" })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            if signal.get() {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        )
}

/// Renders the Startup & Session Resume section (remember last workspace & active document).
fn session_resume_section(
    exp: TypstExperienceSettings,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .pb_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Startup & Session Resume")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(view().flex_1())
                .child(pill_badge(move || {
                    if exp.remember_last_session.get() {
                        "Resume On".to_owned()
                    } else {
                        "Fresh Start".to_owned()
                    }
                })),
        )
        .child(toggle_setting_row(
            "Remember Last Workspace & Document",
            "Restore your last workspace, open tabs, preview layout, sidebar, and cursor state from before closing",
            exp.remember_last_session,
            on_change,
        ))
        .child(
            text(move || exp.session_summary.get())
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// Renders the Typst Experience & Smooth Scrolling live toggles section.
fn typst_experience_section(
    exp: TypstExperienceSettings,
    on_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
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
                    text("Typst Experience & Smooth Scrolling")
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .on_press(move || {
                            let next = exp
                                .math_conceal_mode
                                .with_untracked(|m| next_math_conceal_mode(m));
                            exp.math_conceal_mode.set(next.to_owned());
                            exp.math_conceal_enabled.set(next != "off");
                            on_change();
                        })
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().secondary)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(move || {
                                exp.math_conceal_mode
                                    .with(|m| format!("Conceal Tier: {}", m.to_ascii_uppercase()))
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().secondary_foreground),
                        ),
                ),
        )
        .child(toggle_setting_row(
            "Smooth Scrolling",
            "Interpolate wheel and sync scrolling across editor and preview panes",
            exp.smooth_scrolling,
            on_change,
        ))
        .child(toggle_setting_row(
            "Mini Animate (Smooth Cursor, Panels & Modals)",
            "GPU-composited cursor trail while typing/jumping plus smooth panel resize & modal open",
            exp.mini_animate_enabled,
            on_change,
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .py(px(2.0))
                .child(
                    text("Cursor Trail Style (mini.animate)")
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .accessibility_label("Cycle Mini Animate Cursor Trail Style")
                        .on_press(move || {
                            exp.mini_animate_cursor_style.update(|s| *s = s.next());
                            on_change();
                        })
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().secondary)
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(move || {
                                format!(
                                    "Cursor: {}",
                                    exp.mini_animate_cursor_style.get().label()
                                )
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().secondary_foreground),
                        ),
                ),
        )
        .child(toggle_setting_row(
            "Inline Math Concealing",
            "Render Typst $...$ symbols, scripts, and accents inline (reveals on caret line)",
            exp.math_conceal_enabled,
            on_change,
        ))
        .child(toggle_setting_row(
            "Smart Lists & Auto-Renumbering",
            "Continue bullets/enums on Enter and keep numeric Typst lists sequentially numbered",
            exp.auto_renumber_lists,
            on_change,
        ))
        .child(toggle_setting_row(
            "Hover Periscope SVG",
            "Show rendered Tinymist Hover Periscope SVG snapshots in hover tooltips",
            exp.hover_periscope,
            on_change,
        ))
        .child(toggle_setting_row(
            "Image-Preserving Dark Mode",
            "Keep raster photos and figures uninverted while darkening Typst preview pages",
            exp.preserve_images_in_dark,
            on_change,
        ))
        .child(toggle_setting_row(
            "Opt-in Typst Prose Shortcuts (Ctrl+B / Ctrl+I / Ctrl+U)",
            "Writer-mode formatting shortcuts in .typ/.md (Alt+Shift+B/I/U always active)",
            exp.prose_shortcuts,
            on_change,
        ))
        .child(toggle_setting_row(
            "Auto-Expand Math Snippets",
            "Automatically expand Typst math abbreviations while typing inside $...$",
            exp.auto_expand_math_snippets,
            on_change,
        ))
}

/// Renders the centered User Settings modal (backward-compatible 14-parameter wrapper).
///
/// For live Typst Experience & Smooth Scrolling toggles inside the modal, call
/// [`settings_modal_with_experience`] and pass `Some(TypstExperienceSettings { ... })`.
#[allow(clippy::too_many_arguments, dead_code)]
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
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
    on_save_and_apply: impl Fn() + Copy + 'static,
    on_auto_detect: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    settings_modal_with_experience(
        family_idx,
        dark_mode,
        on_select_family,
        on_toggle_dark_mode,
        typst_path_input,
        tinymist_path_input,
        typst_icon_size_px,
        live_state,
        on_decrease_icon_size,
        on_reset_icon_size,
        on_increase_icon_size,
        on_set_icon_size,
        on_save_and_apply,
        on_auto_detect,
        on_close,
        None,
        || {},
    )
}

/// Renders the centered User Settings modal where users can pick UI themes (including Dracula),
/// paste paths to system `typst` and `tinymist` executables, auto-detect from `PATH`, toggle
/// live Typst Experience & Smooth Scrolling preferences, and save settings persistently.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_modal_with_experience(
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
    on_set_icon_size: impl Fn(u16) + Copy + 'static,
    on_save_and_apply: impl Fn() + Copy + 'static,
    on_auto_detect: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
    experience: Option<TypstExperienceSettings>,
    on_experience_change: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let modal_mode = experience.map_or(MotionMode::Instant, |exp| {
        MotionMode::resolve(
            exp.mini_animate_enabled.get_untracked(),
            false,
            reduce_motion(),
        )
    });
    let modal_motion = modal_enter_motion(modal_mode);
    view()
        .absolute()
        .top(px(48.0))
        .left_0()
        .right_0()
        .items_center()
        .child(
            view()
                .bind_motion(&modal_motion)
                .w(px(560.0))
                .max_h(px(640.0))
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
                            view().flex_shrink(0.0).child(close_action_button(
                                "Close",
                                "Close Settings (Esc)",
                                on_close,
                            )),
                        ),
                )
                // Scrollable Body
                .child(
                    scroll().smooth_wheel(true).flex_1().child(
                        view()
                            .flex_col()
                            .gap_3()
                            .pr(px(12.0))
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
                                                let fam =
                                                    FAMILIES[family_idx.get() % FAMILIES.len()];
                                                let mode = if dark_mode.get() {
                                                    "Dark"
                                                } else {
                                                    "Light"
                                                };
                                                format!("{} · {}", fam.label, mode)
                                            }))
                                            .child(action_button(
                                                move || {
                                                    if dark_mode.get() {
                                                        "Light Mode"
                                                    } else {
                                                        "Dark Mode"
                                                    }
                                                },
                                                ButtonVariant::Ghost,
                                                on_toggle_dark_mode,
                                            )),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_1()
                                            .children(FAMILIES.iter().enumerate().map(
                                                |(idx, fam)| {
                                                    let is_selected = move || {
                                                        (family_idx.get() % FAMILIES.len()) == idx
                                                    };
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
                                                },
                                            )),
                                    )
                                    .child(when(
                                        move || {
                                            FAMILIES[family_idx.get() % FAMILIES.len()].id
                                                == "dracula"
                                                && dark_mode.get()
                                        },
                                        move || {
                                            text("Dracula Palette: Background #282A36 · Foreground #F8F8F2 · Accent #BD93F9")
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground)
                                        },
                                    ))
                                    .child(when(
                                        move || {
                                            FAMILIES[family_idx.get() % FAMILIES.len()].id
                                                == "material"
                                                && dark_mode.get()
                                        },
                                        move || {
                                            text("Material Palette: Background #212121 · Foreground #EEFFFF · Accent #80CBC4")
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground)
                                        },
                                    ))
                                    .child(when(
                                        move || {
                                            FAMILIES[family_idx.get() % FAMILIES.len()].id
                                                == "tokyo-night"
                                        },
                                        move || {
                                            text(move || {
                                                if dark_mode.get() {
                                                    "Tokyo Night Palette: Background #1A1B26 · Foreground #C0CAF5 · Accent #7AA2F7"
                                                } else {
                                                    "Tokyo Night Day Palette: Background #E1E2E7 · Foreground #343B58 · Accent #3760BF"
                                                }
                                            })
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground)
                                        },
                                    ))
                                    .child(when(
                                        move || {
                                            FAMILIES[family_idx.get() % FAMILIES.len()].id
                                                == "catppuccin"
                                        },
                                        move || {
                                            text(move || {
                                                if dark_mode.get() {
                                                    "Catppuccin Mocha Palette: Background #1E1E2E · Foreground #CDD6F4 · Accent #CBA6F7"
                                                } else {
                                                    "Catppuccin Latte Palette: Background #EFF1F5 · Foreground #4C4F69 · Accent #8839EF"
                                                }
                                            })
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground)
                                        },
                                    )),
                            )
                            // Startup & Session Resume Section
                            .child(when(
                                move || experience.is_some(),
                                move || {
                                    let exp = experience.expect("checked Some");
                                    session_resume_section(exp, on_experience_change)
                                },
                            ))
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
                                                                .unwrap_or_else(|| {
                                                                    "Detected".to_owned()
                                                                })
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
                                                    |t| {
                                                        format!(
                                                            "Resolved ({:?}): {}",
                                                            t.source,
                                                            t.path.display()
                                                        )
                                                    },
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
                                                live_state.with(|s| {
                                                    match (&s.detected_tinymist, s.tinymist_pid) {
                                                        (Some(_), Some(pid)) => {
                                                            format!("Running (PID {pid})")
                                                        }
                                                        (Some(t), None) => t
                                                            .version
                                                            .clone()
                                                            .unwrap_or_else(|| {
                                                                "Detected".to_owned()
                                                            }),
                                                        (None, _) => "Not Detected".to_owned(),
                                                    }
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
                                                    |t| {
                                                        format!(
                                                            "Resolved ({:?}): {}",
                                                            t.source,
                                                            t.path.display()
                                                        )
                                                    },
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
                                                text("Toolbar, Sidebar & Math Icons Size")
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
                                        text("Resize icons across the app toolbar, left rail, Typst preview bar, and math symbol palette (12px–36px):")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child({
                                        let mut presets =
                                            view().flex_row().flex_wrap().items_center().gap_1();
                                        for (px_val, label) in [
                                            (16_u16, "16px Small"),
                                            (20_u16, "20px Default"),
                                            (24_u16, "24px Large"),
                                            (28_u16, "28px XL"),
                                            (32_u16, "32px Huge"),
                                        ] {
                                            let is_sel = move || typst_icon_size_px.get() == px_val;
                                            presets = presets.child(
                                                button()
                                                    .accessibility_label(format!(
                                                        "Set Toolbar Icon Size to {label}"
                                                    ))
                                                    .selected(is_sel)
                                                    .on_press(move || on_set_icon_size(px_val))
                                                    .cursor(Cursor::Pointer)
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .border_1()
                                                    .border_color(move || {
                                                        if is_sel() {
                                                            theme().primary
                                                        } else {
                                                            theme().border
                                                        }
                                                    })
                                                    .bg(move || {
                                                        if is_sel() {
                                                            theme().primary
                                                        } else {
                                                            theme().secondary
                                                        }
                                                    })
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .child(
                                                        text(label)
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                if is_sel() {
                                                                    theme().primary_foreground
                                                                } else {
                                                                    theme().secondary_foreground
                                                                }
                                                            }),
                                                    ),
                                            );
                                        }
                                        presets
                                    })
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
                                                "Reset (20px)",
                                                ButtonVariant::Ghost,
                                                on_reset_icon_size,
                                            )),
                                    ),
                            )
                            // Typst Experience & Smooth Scrolling Live Toggles Section
                            .child(when(
                                move || experience.is_some(),
                                move || {
                                    let exp = experience.expect("checked Some");
                                    typst_experience_section(exp, on_experience_change)
                                },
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
