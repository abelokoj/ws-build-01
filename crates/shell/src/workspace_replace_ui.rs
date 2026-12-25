//! Workspace Search & Replace modal.
//!
//! Renders a centered `760 px × 540 px` floating modal with reactive Find, Replace, Include Globs,
//! and Exclude Globs inputs, `Aa Case` / `.* Regex` toggle pills, `Preview Matches` /
//! `Replace Selected` / `Close` action buttons, and a scrollable per-file diff preview with
//! selectable file checkboxes and semantic before/after line tints.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use ecclesia_ui::controls::{
    ButtonVariant, action_button, action_button_disabled, bar_tooltip, close_action_button,
    pill_badge, search_input_with_focus,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, input, theme};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::cursor_motion::{MotionMode, modal_enter_motion};

/// Single before/after line replacement preview inside [`WorkspaceReplaceFileEntry::diffs`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct WorkspaceReplaceLineDiff {
    /// 1-based source line number in the target file.
    pub line_number: usize,
    /// Original line content prior to replacement.
    pub before: String,
    /// Proposed line content after applying the replacement.
    pub after: String,
}

/// Matched workspace file entry displayed inside [`WorkspaceReplaceState::files`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct WorkspaceReplaceFileEntry {
    /// Workspace-relative display path (e.g. `"crates/shell/src/lib.rs"`).
    pub rel_path: String,
    /// Absolute path on disk used when opening or writing replacements.
    pub abs_path: PathBuf,
    /// Total number of individual occurrences matched in this file.
    pub match_count: usize,
    /// Whether this file is checked for inclusion in `Replace Selected`.
    pub selected: bool,
    /// Previewed before/after line diffs for this file.
    pub diffs: Vec<WorkspaceReplaceLineDiff>,
}

/// Reactive view-model state backing [`workspace_replace_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct WorkspaceReplaceState {
    /// Whether the workspace Search & Replace modal is currently visible.
    pub open: bool,
    /// Match letter casing strictly (`Aa Case`).
    pub case_sensitive: bool,
    /// Interpret the Find input as a regular expression (`.* Regex`).
    pub use_regex: bool,
    /// Live status banner shown after previewing or applying replacements.
    pub status_message: String,
    /// Matched workspace files with per-file selection flags and line diffs.
    pub files: Vec<WorkspaceReplaceFileEntry>,
    /// Whether smooth UI motion plays a GPU enter transition when opening this modal.
    pub animate_open: bool,
}

impl WorkspaceReplaceState {
    /// Total number of matched occurrences across all listed files.
    #[must_use]
    pub(crate) fn total_matches(&self) -> usize {
        self.files.iter().map(|f| f.match_count).sum()
    }

    /// Number of currently checked files.
    #[must_use]
    pub(crate) fn selected_file_count(&self) -> usize {
        self.files.iter().filter(|f| f.selected).count()
    }

    /// Total number of matched occurrences across currently checked files.
    #[must_use]
    pub(crate) fn selected_match_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.selected)
            .map(|f| f.match_count)
            .sum()
    }

    /// Toggles the checked state of the file at `index`, if present.
    pub(crate) fn toggle_file(&mut self, index: usize) {
        if let Some(file) = self.files.get_mut(index) {
            file.selected = !file.selected;
        }
    }

    /// Checks or unchecks every matched file in [`Self::files`].
    pub(crate) fn set_all_selected(&mut self, selected: bool) {
        for file in &mut self.files {
            file.selected = selected;
        }
    }
}

/// Renders the centered `760 px × 540 px` Workspace Search & Replace modal.
///
/// Submitting any of the four text fields invokes `on_preview()`. Clicking a diff line jumps to
/// that file and 1-based line via `on_open_file(abs_path, line_number)`. Pressing `Esc` or
/// clicking the dimmed backdrop dismisses the modal via `on_close()`.
#[expect(
    clippy::too_many_arguments,
    reason = "NSH modal view component accepts discrete field signals and Copy event callbacks"
)]
pub(crate) fn workspace_replace_modal_view(
    state: Signal<WorkspaceReplaceState>,
    find_pattern: Signal<String>,
    replace_with: Signal<String>,
    include_globs: Signal<String>,
    exclude_globs: Signal<String>,
    on_preview: impl Fn() + Copy + 'static,
    on_replace_selected: impl Fn() + Copy + 'static,
    on_open_file: impl Fn(PathBuf, usize) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    on_key_with(
        "escape",
        KeyOptions {
            scope: KeyScope::App,
            when: When::Always,
            repeat: false,
            pass_through: false,
            for_focus: false,
            over_focused: OverFocused::Always,
        },
        move |_| on_close(),
    );

    let modal_motion = modal_enter_motion(MotionMode::resolve(
        state.with_untracked(|s| s.animate_open),
        false,
        reduce_motion(),
    ));

    view()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.34))
        .child(
            button()
                .accessibility_label("Dismiss Workspace Search and Replace")
                .on_press(on_close)
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("workspace-replace-modal")
                .w(px(760.0))
                .h(px(540.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                .overflow_hidden()
                // 1. Header Bar
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().sidebar)
                        .child(icon_view(Icon::Search, 15.0))
                        .child(
                            text("Workspace Search & Replace")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            state.with(|s| {
                                format!(
                                    "{} matches | {}/{} files",
                                    s.total_matches(),
                                    s.selected_file_count(),
                                    s.files.len()
                                )
                            })
                        }))
                        .child(close_action_button(
                            "Close",
                            "Close Workspace Search & Replace (Esc)",
                            on_close,
                        )),
                )
                // 2. Search / Replace / Globs Input Panel + Action Bar
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex_col()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        // Find & Replace row
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(field_label("Find"))
                                        .child(
                                            view()
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(move || theme().input)
                                                .focus_within(|s| {
                                                    s.border_color(move || theme().primary)
                                                        .outline(px(2.0))
                                                        .outline_color(move || theme().ring)
                                                })
                                                .bg(move || theme().background)
                                                .flex_row()
                                                .items_center()
                                                .child(search_input_with_focus(
                                                    "Search text or regex...",
                                                    find_pattern,
                                                    true,
                                                    move |_: &str| on_preview(),
                                                )),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(field_label("Replace with"))
                                        .child(compact_text_field(
                                            replace_with,
                                            "Replacement text...",
                                            36.0,
                                            on_preview,
                                        )),
                                ),
                        )
                        // Include & Exclude globs row
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(field_label("Include globs"))
                                        .child(compact_text_field(
                                            include_globs,
                                            "*.typ, *.rs, *.md",
                                            30.0,
                                            on_preview,
                                        )),
                                )
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(field_label("Exclude globs"))
                                        .child(compact_text_field(
                                            exclude_globs,
                                            "!target/**, !.git/**",
                                            30.0,
                                            on_preview,
                                        )),
                                ),
                        )
                        // Toggle Pills & Action Buttons Row
                        .child(
                            view()
                                .pt(px(2.0))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(option_toggle_pill(
                                    "Aa Case",
                                    "Toggle Case Sensitive Search",
                                    move || state.with(|s| s.case_sensitive),
                                    move || {
                                        state.update(|s| s.case_sensitive = !s.case_sensitive);
                                        on_preview();
                                    },
                                ))
                                .child(option_toggle_pill(
                                    ".* Regex",
                                    "Toggle Regular Expression Search",
                                    move || state.with(|s| s.use_regex),
                                    move || {
                                        state.update(|s| s.use_regex = !s.use_regex);
                                        on_preview();
                                    },
                                ))
                                .child(when(
                                    move || state.with(|s| !s.files.is_empty()),
                                    move || {
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .child(action_button(
                                                "All",
                                                ButtonVariant::Ghost,
                                                move || state.update(|s| s.set_all_selected(true)),
                                            ))
                                            .child(action_button(
                                                "None",
                                                ButtonVariant::Ghost,
                                                move || state.update(|s| s.set_all_selected(false)),
                                            ))
                                    },
                                ))
                                .child(view().flex_1())
                                .child(action_button(
                                    "Preview Matches",
                                    ButtonVariant::Secondary,
                                    on_preview,
                                ))
                                .child(action_button_disabled(
                                    move || {
                                        state.with(|s| {
                                            let n = s.selected_match_count();
                                            if n > 0 {
                                                format!("Replace Selected ({n})")
                                            } else {
                                                "Replace Selected".to_owned()
                                            }
                                        })
                                    },
                                    ButtonVariant::Primary,
                                    move || state.with(|s| s.selected_match_count() == 0),
                                    on_replace_selected,
                                )),
                        ),
                )
                // 3. Optional Status Banner
                .child(when(
                    move || state.with(|s| !s.status_message.trim().is_empty()),
                    move || {
                        view()
                            .px(px(14.0))
                            .py(px(6.0))
                            .border_b_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().muted)
                            .child(
                                text(move || state.with(|s| s.status_message.clone()))
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                    },
                ))
                // 4. Scrollable Per-File Diff Results List
                .child(
                    scroll().smooth_wheel(true).flex_1().child(
                        view()
                            .flex_col()
                            .p_3()
                            .gap_2()
                            .child(when(
                                move || state.with(|s| s.files.is_empty()),
                                move || {
                                    view().p_3().child(
                                        text("Enter a Find pattern and press Preview Matches to inspect workspace diffs.")
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                                },
                            ))
                            .child(each(
                                move || {
                                    state.with(|s| {
                                        s.files
                                            .iter()
                                            .cloned()
                                            .enumerate()
                                            .collect::<Vec<(usize, WorkspaceReplaceFileEntry)>>()
                                    })
                                },
                                |(idx, entry)| {
                                    let diff_sig = entry
                                        .diffs
                                        .iter()
                                        .map(|d| format!("{}|{}|{}", d.line_number, d.before, d.after))
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    format!(
                                        "{idx}:{}:{}:{}:{diff_sig}",
                                        entry.rel_path,
                                        entry.match_count,
                                        u8::from(entry.selected),
                                    )
                                },
                                move |row_sig, _| {
                                    let (idx, entry) = row_sig.get_untracked();
                                    workspace_replace_file_card(state, idx, entry, on_open_file)
                                },
                            )),
                    ),
                ),
        )
}

/// Renders a single matched file card with a selection checkbox, relative path, match badge,
/// and indented before/after diff preview lines.
fn workspace_replace_file_card(
    state: Signal<WorkspaceReplaceState>,
    idx: usize,
    entry: WorkspaceReplaceFileEntry,
    on_open_file: impl Fn(PathBuf, usize) + Copy + 'static,
) -> impl IntoElement {
    let selected = entry.selected;
    let abs_path = entry.abs_path.clone();
    let match_label = if entry.match_count == 1 {
        "1 match".to_owned()
    } else {
        format!("{} matches", entry.match_count)
    };

    let mut diffs_col = view().flex_col().pl(px(24.0)).gap(px(4.0));
    for diff in entry.diffs {
        let jump_path = abs_path.clone();
        let line_no = diff.line_number;
        let line_a11y = format!("Open {} line {line_no}", entry.rel_path);
        diffs_col = diffs_col.child(
            button()
                .accessibility_label(line_a11y)
                .cursor(Cursor::Pointer)
                .on_press(move || on_open_file(jump_path.clone(), line_no))
                .w_full()
                .rounded(px(6.0))
                .flex_col()
                .items_start()
                .gap(px(2.0))
                .hover(|s| s.opacity(0.92))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(diff_line_strip(line_no, "-", diff.before, true))
                .child(diff_line_strip(line_no, "+", diff.after, false)),
        );
    }

    let check_a11y = format!("Toggle replacement selection for {}", entry.rel_path);

    view()
        .p_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(move || {
            if selected {
                theme().border
            } else {
                theme().muted
            }
        })
        .bg(move || theme().card)
        .flex_col()
        .gap_2()
        // File Header Row
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    button()
                        .accessibility_label(check_a11y)
                        .selected(move || selected)
                        .cursor(Cursor::Pointer)
                        .hit_slop(EdgeInsets::all(px(3.0)))
                        .on_press(move || state.update(|s| s.toggle_file(idx)))
                        .w(px(18.0))
                        .h(px(18.0))
                        .flex_shrink(0.0)
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(move || {
                            if selected {
                                theme().primary
                            } else {
                                theme().input
                            }
                        })
                        .bg(move || {
                            if selected {
                                theme().primary
                            } else {
                                theme().background
                            }
                        })
                        .hover(move |s| {
                            s.bg(move || {
                                if selected {
                                    theme().primary.opacity(0.88)
                                } else {
                                    theme().accent
                                }
                            })
                        })
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(when(
                            move || selected,
                            move || {
                                icon_view_tinted(Icon::Check, 11.0, move || {
                                    theme().primary_foreground
                                })
                            },
                        )),
                )
                .child(icon_view(Icon::FileText, 13.0))
                .child(
                    view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                        text(entry.rel_path)
                            .text_xs()
                            .number_of_lines(1)
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || {
                                if selected {
                                    theme().card_foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    ),
                )
                .child(pill_badge(match_label)),
        )
        .child(diffs_col)
}

/// Renders a single before (`is_before = true`, tinted via `theme().destructive`) or after
/// (`is_before = false`, tinted via `theme().primary`) diff line strip.
fn diff_line_strip(
    line_number: usize,
    marker: &'static str,
    line_text: String,
    is_before: bool,
) -> impl IntoElement {
    let prefix = format!("{marker} {line_number:>4}");
    view()
        .w_full()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(move || {
            if is_before {
                theme().destructive.opacity(0.32)
            } else {
                theme().primary.opacity(0.32)
            }
        })
        .bg(move || {
            if is_before {
                theme().destructive.opacity(0.12)
            } else {
                theme().primary.opacity(0.12)
            }
        })
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            view().w(px(48.0)).flex_shrink(0.0).child(
                text(prefix)
                    .text_size(px(11.0))
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || {
                        if is_before {
                            theme().destructive
                        } else {
                            theme().primary
                        }
                    }),
            ),
        )
        .child(
            view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                text(line_text)
                    .text_xs()
                    .number_of_lines(1)
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .text_color(move || {
                        if is_before {
                            theme().destructive
                        } else {
                            theme().primary
                        }
                    }),
            ),
        )
}

fn field_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn compact_text_field(
    value: Signal<String>,
    placeholder: &'static str,
    height_px: f32,
    on_submit: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .rounded(px(6.0))
        .border_1()
        .border_color(move || theme().input)
        .focus_within(|s| {
            s.border_color(move || theme().primary)
                .outline(px(2.0))
                .outline_color(move || theme().ring)
        })
        .bg(move || theme().background)
        .flex_row()
        .items_center()
        .child(
            input()
                .label(placeholder)
                .value(move || value.get())
                .on_change(move |next: &str| value.set(next.to_owned()))
                .on_submit(move |_: &str| on_submit())
                .placeholder(placeholder)
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .auto_correct(false)
                .flex_1()
                .h(px(height_px))
                .px(px(10.0))
                .text_xs()
                .text_color(move || theme().foreground),
        )
}

fn option_toggle_pill(
    label: &'static str,
    a11y_label: &'static str,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    button()
        .accessibility_label(a11y_label)
        .tooltip(bar_tooltip(a11y_label))
        .selected(active)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px(px(10.0))
        .rounded(move || theme().radius * 0.75)
        .border_1()
        .border_color(move || {
            if active() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if active() {
                theme().primary
            } else {
                theme().secondary
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active() {
                    theme().primary.opacity(0.88)
                } else {
                    theme().accent
                }
            })
        })
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .items_center()
        .justify_center()
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if active() {
                        theme().primary_foreground
                    } else if hovered.get() {
                        theme().accent_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_counts_and_selection_toggles_work() {
        let mut state = WorkspaceReplaceState {
            open: true,
            case_sensitive: false,
            use_regex: false,
            status_message: String::new(),
            animate_open: true,
            files: vec![
                WorkspaceReplaceFileEntry {
                    rel_path: "a.typ".to_owned(),
                    abs_path: PathBuf::from("a.typ"),
                    match_count: 3,
                    selected: true,
                    diffs: vec![WorkspaceReplaceLineDiff {
                        line_number: 4,
                        before: "old".to_owned(),
                        after: "new".to_owned(),
                    }],
                },
                WorkspaceReplaceFileEntry {
                    rel_path: "b.rs".to_owned(),
                    abs_path: PathBuf::from("b.rs"),
                    match_count: 2,
                    selected: false,
                    diffs: Vec::new(),
                },
            ],
        };

        assert_eq!(state.total_matches(), 5);
        assert_eq!(state.selected_file_count(), 1);
        assert_eq!(state.selected_match_count(), 3);

        state.toggle_file(1);
        assert_eq!(state.selected_file_count(), 2);
        assert_eq!(state.selected_match_count(), 5);

        state.set_all_selected(false);
        assert_eq!(state.selected_file_count(), 0);
        assert_eq!(state.selected_match_count(), 0);
    }
}
