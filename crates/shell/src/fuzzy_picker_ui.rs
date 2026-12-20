//! Split-preview fuzzy picker modal for workspace files, grep, buffers, symbols, and Git changes.
//!
//! Renders a centered `820 px × 520 px` floating modal with five mode tabs (`Files`, `Grep`,
//! `Buffers`, `Symbols`, `Git`), a focused search input, a scrollable fuzzy result list on the
//! left (`360 px`), and a live monospace code preview pane with line numbers and an active-line
//! highlight on the right.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use ecclesia_ui::controls::{
    ButtonVariant, action_button, bar_tooltip, close_action_button, keycap, pill_badge,
    search_input_with_focus,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::AdaptiveColor;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::cursor_motion::{MotionMode, modal_enter_motion};

/// Active search source mode in [`fuzzy_picker_modal_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum FuzzyPickerTab {
    /// Fuzzy-find workspace files by relative path.
    #[default]
    Files,
    /// Live workspace text search (line-level matches).
    Grep,
    /// Open editor tabs / active buffers.
    Buffers,
    /// Document and workspace symbols (headings, functions, labels, types).
    Symbols,
    /// Modified, staged, and untracked Git status entries.
    Git,
}

impl FuzzyPickerTab {
    /// All picker tabs in left-to-right tab-bar order.
    pub(crate) const ALL: [Self; 5] = [
        Self::Files,
        Self::Grep,
        Self::Buffers,
        Self::Symbols,
        Self::Git,
    ];

    /// Short display label rendered on the mode tab pill.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Grep => "Grep",
            Self::Buffers => "Buffers",
            Self::Symbols => "Symbols",
            Self::Git => "Git",
        }
    }

    /// Semantic monochrome icon paired with this mode tab.
    #[must_use]
    pub(crate) const fn icon(self) -> Icon {
        match self {
            Self::Files => Icon::Folder,
            Self::Grep => Icon::Search,
            Self::Buffers => Icon::Layers,
            Self::Symbols => Icon::Code,
            Self::Git => Icon::GitBranch,
        }
    }

    /// Advances to the next tab in [`Self::ALL`], wrapping around.
    #[must_use]
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Files => Self::Grep,
            Self::Grep => Self::Buffers,
            Self::Buffers => Self::Symbols,
            Self::Symbols => Self::Git,
            Self::Git => Self::Files,
        }
    }

    /// Moves to the previous tab in [`Self::ALL`], wrapping around.
    #[must_use]
    pub(crate) const fn prev(self) -> Self {
        match self {
            Self::Files => Self::Git,
            Self::Grep => Self::Files,
            Self::Buffers => Self::Grep,
            Self::Symbols => Self::Buffers,
            Self::Git => Self::Symbols,
        }
    }

    /// Contextual empty-state message when a tab has no matching entries.
    #[must_use]
    pub(crate) const fn empty_hint(self) -> &'static str {
        match self {
            Self::Files => "No matching workspace files.",
            Self::Grep => "Type a pattern to search across workspace files.",
            Self::Buffers => "No matching open buffers.",
            Self::Symbols => "No matching symbols in the current workspace.",
            Self::Git => "No matching Git changes in the active repository.",
        }
    }
}

/// Single selectable result row inside [`FuzzyPickerState::entries`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FuzzyPickerEntry {
    /// Stable unique identifier used as the NSH list reconciliation key.
    pub id: String,
    /// Primary title (filename, symbol name, or matched line preview).
    pub title: String,
    /// Dimmed secondary context (relative path, container scope, or snippet).
    pub subtitle: String,
    /// Compact right-aligned badge text (e.g. `"MOD"`, `"fn"`, `"tab"`, `".typ"`).
    pub badge: String,
    /// Target file path on disk, if backed by a file.
    pub file_path: Option<PathBuf>,
    /// Existing open tab identifier, if jumping directly to an open buffer.
    pub tab_id: Option<u64>,
    /// 1-based target line number (`0` when no specific line is targeted).
    pub line_1based: usize,
}

/// Reactive view-model state backing [`fuzzy_picker_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FuzzyPickerState {
    /// Whether the split-preview fuzzy picker modal is currently visible.
    pub open: bool,
    /// Active search mode tab (`Files`, `Grep`, `Buffers`, `Symbols`, `Git`).
    pub tab: FuzzyPickerTab,
    /// Current query mirrored from the search input.
    pub query: String,
    /// Currently highlighted entry index inside [`Self::entries`].
    pub selected_idx: usize,
    /// Filtered and ranked result entries shown in the left column.
    pub entries: Vec<FuzzyPickerEntry>,
    /// Header title displayed at the top of the right-hand preview pane.
    pub preview_title: String,
    /// Numbered source lines (`(line_1based, text)`) rendered in the preview pane.
    pub preview_lines: Vec<(usize, String)>,
    /// 1-based line number highlighted with a subtle primary tint (`0` disables highlighting).
    pub preview_highlight_line: usize,
    /// Whether smooth UI motion plays a GPU enter transition when opening this modal.
    pub animate_open: bool,
}

impl FuzzyPickerState {
    /// Returns the currently highlighted entry, if [`Self::entries`] is non-empty.
    #[must_use]
    pub(crate) fn selected_entry(&self) -> Option<&FuzzyPickerEntry> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = self.selected_idx.min(self.entries.len() - 1);
        self.entries.get(idx)
    }

    /// Clamps [`Self::selected_idx`] into the valid range for [`Self::entries`].
    pub(crate) fn clamp_selection(&mut self) {
        if self.entries.is_empty() {
            self.selected_idx = 0;
        } else if self.selected_idx >= self.entries.len() {
            self.selected_idx = self.entries.len() - 1;
        }
    }
}

/// Renders the centered `820 px × 520 px` split-preview fuzzy picker modal.
///
/// Keyboard bindings active while mounted:
/// - `↑` / `↓`: move the active selection and trigger `on_highlight(idx)` to refresh the preview.
/// - `Enter`: open the highlighted entry via `on_open(entry)`.
/// - `Tab` / `Shift+Tab`: cycle through [`FuzzyPickerTab::ALL`] via `on_select_tab(tab)`.
/// - `Esc` (or clicking the dimmed backdrop): close the modal via `on_close()`.
pub(crate) fn fuzzy_picker_modal_view(
    state: Signal<FuzzyPickerState>,
    query: Signal<String>,
    on_select_tab: impl Fn(FuzzyPickerTab) + Copy + 'static,
    on_query_change: impl Fn(String) + Copy + 'static,
    on_highlight: impl Fn(usize) + Copy + 'static,
    on_open: impl Fn(FuzzyPickerEntry) + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    // Propagate live keystrokes from `search_input_with_focus` to the coordinator whenever
    // the query text diverges from `state.query`.
    effect(move || {
        let next_q = query.get();
        let changed = state.with_untracked(|s| s.query != next_q);
        if changed {
            state.update(|s| {
                s.query = next_q.clone();
                s.selected_idx = 0;
            });
            on_query_change(next_q);
        }
    });

    let nav_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };
    let single_opts = KeyOptions {
        repeat: false,
        ..nav_opts
    };

    on_key_with("escape", single_opts, move |_| on_close());
    on_key_with("down", nav_opts, move |_| {
        let next_idx = state.with_untracked(|s| {
            if s.entries.is_empty() {
                None
            } else {
                Some((s.selected_idx + 1) % s.entries.len())
            }
        });
        if let Some(idx) = next_idx {
            state.update(|s| s.selected_idx = idx);
            on_highlight(idx);
        }
    });
    on_key_with("up", nav_opts, move |_| {
        let next_idx = state.with_untracked(|s| {
            if s.entries.is_empty() {
                None
            } else {
                Some(s.selected_idx.checked_sub(1).unwrap_or(s.entries.len() - 1))
            }
        });
        if let Some(idx) = next_idx {
            state.update(|s| s.selected_idx = idx);
            on_highlight(idx);
        }
    });
    on_key_with("tab", single_opts, move |_| {
        let next_tab = state.with_untracked(|s| s.tab.next());
        state.update(|s| {
            s.tab = next_tab;
            s.selected_idx = 0;
        });
        on_select_tab(next_tab);
    });
    on_key_with("shift+tab", single_opts, move |_| {
        let prev_tab = state.with_untracked(|s| s.tab.prev());
        state.update(|s| {
            s.tab = prev_tab;
            s.selected_idx = 0;
        });
        on_select_tab(prev_tab);
    });
    // Handle Enter when focus has moved away from the search input without double-firing on submit.
    on_key_with(
        "enter",
        KeyOptions {
            over_focused: OverFocused::Never,
            ..single_opts
        },
        move |_| {
            if let Some(entry) = state.with_untracked(|s| s.selected_entry().cloned()) {
                on_open(entry);
            }
        },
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
        .child(
            button()
                .accessibility_label("Dismiss Fuzzy Picker")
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
                .test_id("fuzzy-picker-modal")
                .w(px(820.0))
                .h(px(520.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                .overflow_hidden()
                // 1. Top Bar: Mode Tabs + Match Count Badge + Close Button
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().sidebar)
                        .child(fuzzy_mode_tabs_bar(state, on_select_tab))
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            state.with(|s| match s.entries.len() {
                                0 => "0 matches".to_owned(),
                                1 => "1 match".to_owned(),
                                n => format!("{n} matches"),
                            })
                        }))
                        .child(close_action_button(
                            "Close",
                            "Close Fuzzy Picker (Esc)",
                            on_close,
                        )),
                )
                // 2. Search Input Strip (`search_input_with_focus`)
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(4.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .child(icon_view(Icon::Search, 15.0))
                        .child(search_input_with_focus(
                            "Fuzzy search files, workspace grep, buffers, symbols, or git...",
                            query,
                            true,
                            move |_: &str| {
                                if let Some(entry) =
                                    state.with_untracked(|s| s.selected_entry().cloned())
                                {
                                    on_open(entry);
                                }
                            },
                        )),
                )
                // 3. Split Body: Left 360px Result List + Right Live Preview Pane
                .child(
                    view()
                        .flex_row()
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_hidden()
                        .child(fuzzy_results_column(state, query, on_highlight, on_open))
                        .child(fuzzy_preview_column(state, on_open)),
                )
                // 4. Footer Keybinding Hint Strip
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().sidebar)
                        .child(keycap("Enter"))
                        .child(footer_hint_label("Open"))
                        .child(footer_hint_sep())
                        .child(keycap("↑/↓"))
                        .child(footer_hint_label("Navigate"))
                        .child(footer_hint_sep())
                        .child(keycap("Tab"))
                        .child(footer_hint_label("Switch Mode"))
                        .child(footer_hint_sep())
                        .child(keycap("Esc"))
                        .child(footer_hint_label("Close"))
                        .child(view().flex_1())
                        .child(
                            text(move || state.with(|s| format!("Mode: {}", s.tab.label())))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
}

/// Renders the clickable mode tab strip (`Files | Grep | Buffers | Symbols | Git`).
fn fuzzy_mode_tabs_bar(
    state: Signal<FuzzyPickerState>,
    on_select_tab: impl Fn(FuzzyPickerTab) + Copy + 'static,
) -> impl IntoElement {
    let mut row = view().flex_row().items_center().gap_1();
    for tab in FuzzyPickerTab::ALL {
        let hovered = signal(false);
        let is_active = move || state.with(|s| s.tab == tab);
        row = row.child(
            button()
                .accessibility_label(tab.label())
                .tooltip(bar_tooltip(format!("Switch to {} mode", tab.label())))
                .selected(is_active)
                .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                .on_press(move || {
                    state.update(|s| {
                        s.tab = tab;
                        s.selected_idx = 0;
                    });
                    on_select_tab(tab);
                })
                .cursor(Cursor::Pointer)
                .h(px(26.0))
                .px(px(8.0))
                .rounded(move || theme().radius * 0.7)
                .border_1()
                .border_color(move || {
                    if is_active() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if is_active() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_active() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(icon_view_tinted(tab.icon(), 12.0, move || {
                    if is_active() {
                        theme().primary_foreground
                    } else if hovered.get() {
                        theme().accent_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }))
                .child(
                    text(tab.label())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if is_active() {
                                theme().primary_foreground
                            } else if hovered.get() {
                                theme().accent_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        );
    }
    row
}

/// Renders the left `360 px` scrollable fuzzy entry list.
fn fuzzy_results_column(
    state: Signal<FuzzyPickerState>,
    query: Signal<String>,
    on_highlight: impl Fn(usize) + Copy + 'static,
    on_open: impl Fn(FuzzyPickerEntry) + Copy + 'static,
) -> impl IntoElement {
    scroll()
        .smooth_wheel(true)
        .w(px(360.0))
        .h_full()
        .flex_shrink(0.0)
        .border_r_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_col()
                .p_2()
                .gap_1()
                .child(when(
                    move || state.with(|s| s.entries.is_empty()),
                    move || {
                        view()
                            .p_3()
                            .flex_col()
                            .items_start()
                            .gap_2()
                            .child(
                                text(move || state.with(|s| s.tab.empty_hint()))
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(when(
                                move || state.with(|s| !s.query.trim().is_empty()),
                                move || {
                                    action_button(
                                        "Clear Query",
                                        ButtonVariant::Secondary,
                                        move || query.set(String::new()),
                                    )
                                },
                            ))
                    },
                ))
                .child(each(
                    move || {
                        state.with(|s| {
                            s.entries
                                .iter()
                                .cloned()
                                .enumerate()
                                .collect::<Vec<(usize, FuzzyPickerEntry)>>()
                        })
                    },
                    |(idx, entry)| {
                        format!(
                            "{idx}:{}:{}:{}:{}:{}",
                            entry.id, entry.title, entry.subtitle, entry.badge, entry.line_1based
                        )
                    },
                    move |row_sig, _| {
                        let (idx, entry) = row_sig.get_untracked();
                        let entry_open = entry.clone();
                        let subtitle_text = if entry.line_1based > 0 {
                            if entry.subtitle.is_empty() {
                                format!("Line {}", entry.line_1based)
                            } else {
                                format!("{}:{}", entry.subtitle, entry.line_1based)
                            }
                        } else {
                            entry.subtitle.clone()
                        };
                        let has_subtitle = !subtitle_text.is_empty();
                        let has_badge = !entry.badge.is_empty();
                        let badge_text = entry.badge.clone();
                        let row_a11y = if subtitle_text.is_empty() {
                            format!("Open {}", entry.title)
                        } else {
                            format!("Open {} ({subtitle_text})", entry.title)
                        };

                        button()
                            .accessibility_label(row_a11y)
                            .cursor(Cursor::Pointer)
                            .selected(move || state.with(|s| s.selected_idx == idx))
                            .on_press(move || {
                                state.update(|s| s.selected_idx = idx);
                                on_highlight(idx);
                                on_open(entry_open.clone());
                            })
                            .w_full()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(move || {
                                if state.with(|s| s.selected_idx == idx) {
                                    theme().primary
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .flex_col()
                            .items_start()
                            .gap(px(2.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .selected_style(|s| s.bg(move || theme().secondary))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                            text(entry.title.clone())
                                                .text_xs()
                                                .number_of_lines(1)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().foreground),
                                        ),
                                    )
                                    .child(when(
                                        move || has_badge,
                                        move || pill_badge(badge_text.clone()),
                                    )),
                            )
                            .child(when(
                                move || has_subtitle,
                                move || {
                                    view().w_full().min_w(px(0.0)).overflow_hidden().child(
                                        text(subtitle_text.clone())
                                            .text_size(px(11.0))
                                            .number_of_lines(1)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                },
                            ))
                    },
                )),
        )
}

/// Renders the right `flex_1` live code preview pane with line numbers and highlight line.
fn fuzzy_preview_column(
    state: Signal<FuzzyPickerState>,
    on_open: impl Fn(FuzzyPickerEntry) + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .flex_col()
        .bg(move || theme().background)
        .overflow_hidden()
        // Preview Header
        .child(
            view()
                .px(px(10.0))
                .py(px(6.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().sidebar)
                .child(icon_view(Icon::FileText, 13.0))
                .child(
                    view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                        text(move || {
                            state.with(|s| {
                                if s.preview_title.is_empty() {
                                    "Preview".to_owned()
                                } else {
                                    s.preview_title.clone()
                                }
                            })
                        })
                        .text_xs()
                        .number_of_lines(1)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                    ),
                )
                .child(when(
                    move || state.with(|s| s.preview_highlight_line > 0),
                    move || {
                        pill_badge(move || {
                            state.with(|s| format!("Ln {}", s.preview_highlight_line))
                        })
                    },
                ))
                .child(when(
                    move || state.with(|s| s.selected_entry().is_some()),
                    move || {
                        action_button("Open", ButtonVariant::Primary, move || {
                            if let Some(entry) =
                                state.with_untracked(|s| s.selected_entry().cloned())
                            {
                                on_open(entry);
                            }
                        })
                    },
                )),
        )
        // Preview Code Lines
        .child(
            scroll().smooth_wheel(true).flex_1().child(
                view()
                    .flex_col()
                    .py(px(6.0))
                    .child(when(
                        move || state.with(|s| s.preview_lines.is_empty()),
                        move || {
                            view().p_3().child(
                                text("Select a result to inspect its source preview.")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                        },
                    ))
                    .child(each(
                        move || {
                            state.with(|s| {
                                let hl = s.preview_highlight_line;
                                let title = s.preview_title.clone();
                                s.preview_lines
                                    .iter()
                                    .map(|(line_no, content)| {
                                        (
                                            title.clone(),
                                            *line_no,
                                            content.clone(),
                                            *line_no == hl && hl > 0,
                                        )
                                    })
                                    .collect::<Vec<(String, usize, String, bool)>>()
                            })
                        },
                        |(title, line_no, content, is_hl)| {
                            format!("{title}:{line_no}:{}:{content}", u8::from(*is_hl))
                        },
                        move |line_sig, _| {
                            let (_, line_no, content, is_highlight) = line_sig.get_untracked();
                            let line_num_str = format!("{line_no:>4}");
                            view()
                                .w_full()
                                .px(px(8.0))
                                .py(px(1.5))
                                .flex_row()
                                .items_start()
                                .gap_2()
                                .border_l_1()
                                .border_color(move || {
                                    if is_highlight {
                                        theme().primary
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .bg(move || {
                                    if is_highlight {
                                        theme().primary.opacity(0.15)
                                    } else {
                                        theme().background
                                    }
                                })
                                .child(
                                    view().w(px(36.0)).flex_shrink(0.0).child(
                                        text(line_num_str)
                                            .text_size(px(11.0))
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .font_weight(if is_highlight {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(move || {
                                                if is_highlight {
                                                    theme().primary
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    ),
                                )
                                .child(
                                    view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                        text(content)
                                            .text_xs()
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .text_color(move || theme().foreground),
                                    ),
                                )
                        },
                    )),
            ),
        )
}

fn footer_hint_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

fn footer_hint_sep() -> impl IntoElement {
    text("|")
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_order_and_cycling_are_consistent() {
        assert_eq!(FuzzyPickerTab::ALL.len(), 5);
        assert_eq!(FuzzyPickerTab::Files.label(), "Files");
        assert_eq!(FuzzyPickerTab::Grep.label(), "Grep");
        assert_eq!(FuzzyPickerTab::Buffers.label(), "Buffers");
        assert_eq!(FuzzyPickerTab::Symbols.label(), "Symbols");
        assert_eq!(FuzzyPickerTab::Git.label(), "Git");

        let mut cur = FuzzyPickerTab::Files;
        for expected in [
            FuzzyPickerTab::Grep,
            FuzzyPickerTab::Buffers,
            FuzzyPickerTab::Symbols,
            FuzzyPickerTab::Git,
            FuzzyPickerTab::Files,
        ] {
            cur = cur.next();
            assert_eq!(cur, expected);
        }
        assert_eq!(FuzzyPickerTab::Files.prev(), FuzzyPickerTab::Git);
    }

    #[test]
    fn state_clamps_and_resolves_selected_entry() {
        let mut state = FuzzyPickerState::default();
        assert!(state.selected_entry().is_none());

        state.entries.push(FuzzyPickerEntry {
            id: "a".to_owned(),
            title: "main.typ".to_owned(),
            subtitle: "src/main.typ".to_owned(),
            badge: ".typ".to_owned(),
            file_path: Some(PathBuf::from("src/main.typ")),
            tab_id: None,
            line_1based: 12,
        });
        state.selected_idx = 5;
        assert_eq!(state.selected_entry().map(|e| e.id.as_str()), Some("a"));
        state.clamp_selection();
        assert_eq!(state.selected_idx, 0);
    }
}
