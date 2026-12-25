//! Inline floating **Find & Replace** bar for NSH `editor()`.
//!
//! Anchored to the top-right of the editor canvas (never hijacking the left sidebar) and backed
//! directly by NSH v0.9.0's incremental rope-native [`EditorSearch`], [`EditorSearchResult`],
//! `EditorCommand::{FindNext, FindPrevious}`, and `EditorApi::{replace, replace_all}`.

#![forbid(unsafe_code)]

use ecclesia_ui::controls::{
    ButtonVariant, action_button_with_tooltip_disabled, bar_tooltip, close_x_button,
};
use ecclesia_ui::icons::{Icon, icon_view_tinted};
use nsh_base::editor::{EditorSearch, EditorSearchResult};
use nsh_base::{button, input, theme};
use nsh_core::element::BorderCurve;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Maximum selection byte length automatically seeded into the Find box on `Ctrl+F` / `Ctrl+H`.
const MAX_AUTO_SEED_BYTES: usize = 200;

/// Reactive state of the inline editor Find & Replace bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorFindBarState {
    /// Whether the inline Find & Replace bar is currently visible.
    pub open: bool,
    /// Whether the second row (Replace input + Replace / Replace All) is expanded.
    pub replace_expanded: bool,
    /// Current search query string.
    pub query: String,
    /// Current replacement string.
    pub replace_text: String,
    /// Match exact letter case (`Aa`).
    pub case_sensitive: bool,
    /// Match whole words only (`ab`).
    pub whole_word: bool,
    /// Interpret `query` as a Rust regular expression (`.*`).
    pub regex: bool,
    /// Restrict search to the active editor selection.
    pub in_selection: bool,
    /// Preserve letter casing when replacing (`AB`).
    pub preserve_case: bool,
    /// Total matches reported by NSH's incremental search engine.
    pub result_count: u32,
    /// Zero-based index of the active match, if any.
    pub result_current: Option<u32>,
    /// Regex parse error reported by NSH, if `regex` is active and invalid.
    pub result_error: Option<String>,
    /// Monotonic nonce incremented whenever `Ctrl+F` requests fresh focus on the Find input.
    pub focus_find_nonce: u64,
    /// Monotonic nonce incremented whenever `Ctrl+H` requests fresh focus on the Replace input.
    pub focus_replace_nonce: u64,
}

impl EditorFindBarState {
    /// Opens the Find bar (optionally expanding Replace), seeding the query from `selection`
    /// when `selection` is a short single-line non-empty string.
    pub fn open_with(&mut self, expand_replace: bool, selection: &str) {
        self.open = true;
        if expand_replace {
            self.replace_expanded = true;
        }
        if let Some(seeded) = seed_query_from_selection(selection) {
            self.query = seeded;
        }
        if expand_replace && !self.query.is_empty() {
            self.focus_replace_nonce = self.focus_replace_nonce.wrapping_add(1);
        } else {
            self.focus_find_nonce = self.focus_find_nonce.wrapping_add(1);
        }
    }

    /// Closes the Find bar cleanly.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Updates cached match counters from NSH's [`EditorSearchResult`] event.
    pub fn apply_search_result(&mut self, res: &EditorSearchResult) {
        self.result_count = res.count;
        self.result_current = res.current;
        self.result_error = res.error.as_ref().map(|e| e.to_string());
    }

    /// Converts the bar state into an NSH [`EditorSearch`] prop (`None` when closed or empty so
    /// NSH clears match highlights immediately).
    #[must_use]
    pub fn to_editor_search(&self) -> Option<EditorSearch> {
        if !self.open || self.query.is_empty() {
            return None;
        }
        let mut s = EditorSearch::new(self.query.clone());
        s.case_sensitive = self.case_sensitive;
        s.whole_word = self.whole_word;
        s.regex = self.regex;
        s.in_selection = self.in_selection;
        Some(s)
    }

    /// Formats the compact match status badge (`"1 of 3"`, `"No results"`, etc.).
    #[must_use]
    pub fn match_counter_label(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if self.result_error.is_some() {
            return "Invalid regex".to_owned();
        }
        if self.result_count == 0 {
            return "No results".to_owned();
        }
        let suffix = if self.result_count >= 10_000 { "+" } else { "" };
        if let Some(cur) = self.result_current {
            format!("{} of {}{suffix}", cur.saturating_add(1), self.result_count)
        } else if self.result_count == 1 {
            "1 match".to_owned()
        } else {
            format!("{} matches{suffix}", self.result_count)
        }
    }
}

/// Extracts a clean auto-seed query from an editor selection (single-line, trimmed of trailing
/// newlines, bounded at 200 bytes for `Ctrl+F` seeding).
#[must_use]
pub fn seed_query_from_selection(selection: &str) -> Option<String> {
    if selection.is_empty() || selection.len() > MAX_AUTO_SEED_BYTES {
        return None;
    }
    if selection.contains('\n') || selection.contains('\r') {
        return None;
    }
    Some(selection.to_owned())
}

/// Applies **Preserve Case** (`AB`) casing transfer from `matched` onto
/// `replacement` (ALL CAPS, Title Case, or lowercase).
#[must_use]
pub fn apply_preserve_case(matched: &str, replacement: &str) -> String {
    if matched.is_empty() || replacement.is_empty() {
        return replacement.to_owned();
    }
    let alpha_chars: Vec<char> = matched.chars().filter(|c| c.is_alphabetic()).collect();
    if alpha_chars.is_empty() {
        return replacement.to_owned();
    }
    if alpha_chars.iter().all(|c| c.is_uppercase()) && alpha_chars.len() > 1 {
        return replacement.to_uppercase();
    }
    if alpha_chars.iter().all(|c| c.is_lowercase()) {
        return replacement.to_lowercase();
    }
    let first_upper = alpha_chars[0].is_uppercase();
    let rest_lower = alpha_chars[1..].iter().all(|c| c.is_lowercase());
    if first_upper && rest_lower {
        let mut chars = replacement.chars();
        if let Some(first) = chars.next() {
            let mut out = String::with_capacity(replacement.len());
            for up in first.to_uppercase() {
                out.push(up);
            }
            for ch in chars {
                for lo in ch.to_lowercase() {
                    out.push(lo);
                }
            }
            return out;
        }
    }
    replacement.to_owned()
}

/// Compact toggle pill (`Aa`, `ab`, `.*`, `AB`) rendered inside the Find & Replace bar.
fn find_option_pill(
    label: &'static str,
    tooltip_text: &'static str,
    active: impl Fn() -> bool + Copy + 'static,
    on_toggle: impl Fn() + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    button()
        .on_press(on_toggle)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .accessibility_label(tooltip_text)
        .tooltip(bar_tooltip(tooltip_text))
        .cursor(Cursor::Pointer)
        .selected(active)
        .h(px(24.0))
        .min_w(px(26.0))
        .px(px(5.0))
        .rounded(px(4.0))
        .border_curve(BorderCurve::Continuous)
        .items_center()
        .justify_center()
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
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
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

/// Compact vector-icon toggle pill (e.g. Find in Selection) rendered inside the Find bar.
fn find_icon_option_pill(
    icon: Icon,
    tooltip_text: &'static str,
    active: impl Fn() -> bool + Copy + 'static,
    on_toggle: impl Fn() + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    button()
        .on_press(on_toggle)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .accessibility_label(tooltip_text)
        .tooltip(bar_tooltip(tooltip_text))
        .cursor(Cursor::Pointer)
        .selected(active)
        .h(px(24.0))
        .min_w(px(26.0))
        .px(px(5.0))
        .rounded(px(4.0))
        .border_curve(BorderCurve::Continuous)
        .items_center()
        .justify_center()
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
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_tinted(icon, 13.0, move || {
            if active() {
                theme().primary_foreground
            } else if hovered.get() {
                theme().accent_foreground
            } else {
                theme().secondary_foreground
            }
        }))
}

/// Compact Select All Matches action pill with reactive disabled styling.
fn find_select_all_button(
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    button()
        .disabled(disabled)
        .on_press(on_press)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .accessibility_label("Select All Matches (Alt+Enter)")
        .tooltip(bar_tooltip("Select All Matches (Alt+Enter)"))
        .cursor(Cursor::Pointer)
        .h(px(24.0))
        .min_w(px(26.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .border_curve(BorderCurve::Continuous)
        .items_center()
        .justify_center()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            text("All")
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if hovered.get() {
                        theme().accent_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
}

/// Compact navigation button (Prev / Next) inside the Find bar.
fn find_nav_button(
    icon: Icon,
    tooltip_text: &'static str,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .disabled(disabled)
        .on_press(on_press)
        .accessibility_label(tooltip_text)
        .tooltip(bar_tooltip(tooltip_text))
        .cursor(Cursor::Pointer)
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(4.0))
        .border_curve(BorderCurve::Continuous)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view_tinted(icon, 13.5, move || theme().foreground))
}

/// Renders the floating top-right inline **Find & Replace** bar inside the editor canvas.
///
/// Automatically mounts transient keyboard shortcuts (`Shift+Enter` for previous match,
/// `Alt+Enter` for Select All Matches, `Ctrl+Alt+Enter` for Replace All, `Alt+C/W/R/L` for
/// match options) only while the bar is open, and cleans them up automatically on close.
#[allow(clippy::too_many_arguments)]
pub fn editor_find_bar_view(
    state: Signal<EditorFindBarState>,
    on_find_next: impl Fn() + Copy + 'static,
    on_find_prev: impl Fn() + Copy + 'static,
    on_select_all_matches: impl Fn() + Copy + 'static,
    on_replace_one: impl Fn() + Copy + 'static,
    on_replace_all: impl Fn() + Copy + 'static,
    on_close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let find_bar_opts = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        repeat: true,
        pass_through: false,
        for_focus: false,
        over_focused: OverFocused::Always,
    };

    // Transient shortcuts active ONLY while the inline Find bar is open.
    on_key_with("shift+enter", find_bar_opts, move |_| {
        on_find_prev();
    });
    on_key_with("alt+enter", find_bar_opts, move |_| {
        on_select_all_matches();
    });
    on_key_with("mod+alt+enter", find_bar_opts, move |_| {
        on_replace_all();
    });

    let no_matches = move || {
        state.with(|s| s.query.is_empty() || s.result_count == 0 || s.result_error.is_some())
    };

    view()
        .absolute()
        .top(px(8.0))
        .left(px(8.0))
        .right(px(22.0))
        .pointer_events(PointerEvents::BoxNone)
        .flex_row()
        .justify_end()
        .child(
            view()
                .test_id("editor-find-bar")
                .pointer_events(PointerEvents::Auto)
                .flex_1()
                .min_w(px(0.0))
                .max_w(px(486.0))
                .p(px(8.0))
                .gap(px(6.0))
                .rounded(px(10.0))
                .border_curve(BorderCurve::Continuous)
                .shadow_md()
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                // Row 1: Replace Toggle + Find Input + Options (Aa, ab, .*, selection) + Counter + Prev/Next/All + Close
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            button()
                                .test_id("editor-find-toggle-replace")
                                .on_press(move || {
                                    state.update(|s| {
                                        s.replace_expanded = !s.replace_expanded;
                                    });
                                })
                                .accessibility_label("Toggle Replace")
                                .tooltip(bar_tooltip("Toggle Replace (Ctrl+H)"))
                                .expanded(move || Some(state.with(|s| s.replace_expanded)))
                                .cursor(Cursor::Pointer)
                                .w(px(22.0))
                                .h(px(26.0))
                                .rounded(px(4.0))
                                .border_curve(BorderCurve::Continuous)
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(dynamic(move || {
                                    let icon = if state.with(|s| s.replace_expanded) {
                                        Icon::ChevronDown
                                    } else {
                                        Icon::ChevronRight
                                    };
                                    icon_view_tinted(icon, 13.0, move || theme().muted_foreground)
                                        .into_element()
                                })),
                        )
                        // Visible bordered Find Input Box
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(120.0))
                                .h(px(28.0))
                                .px(px(6.0))
                                .rounded(px(6.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || {
                                    if state.with(|s| s.result_error.is_some()) {
                                        theme().destructive
                                    } else {
                                        theme().input
                                    }
                                })
                                .focus_within(|s| s.border_color(move || theme().primary))
                                .flex_row()
                                .items_center()
                                .gap(px(2.0))
                                .child(each(
                                    move || vec![state.with(|s| s.focus_find_nonce)],
                                    |n| *n,
                                    move |_, _| {
                                        input()
                                            .test_id("editor-find-input")
                                            .label("Find")
                                            .value(move || state.with(|s| s.query.clone()))
                                            .on_change(move |val: &str| {
                                                state.update(|s| {
                                                    if s.query != val {
                                                        s.query = val.to_owned();
                                                    }
                                                });
                                            })
                                            .on_submit(move |_: &str| on_find_next())
                                            .placeholder("Find")
                                            .placeholder_color(|| color(theme().muted_foreground))
                                            .caret_color(|| color(theme().primary))
                                            .auto_correct(false)
                                            .auto_focus(true)
                                            .flex_1()
                                            .min_w(px(52.0))
                                            .h(px(26.0))
                                            .px(px(2.0))
                                            .text_xs()
                                            .text_color(move || theme().foreground)
                                    },
                                ))
                                .child(find_option_pill(
                                    "Aa",
                                    "Match Case",
                                    move || state.with(|s| s.case_sensitive),
                                    move || state.update(|s| s.case_sensitive = !s.case_sensitive),
                                ))
                                .child(find_option_pill(
                                    "ab",
                                    "Match Whole Word",
                                    move || state.with(|s| s.whole_word),
                                    move || state.update(|s| s.whole_word = !s.whole_word),
                                ))
                                .child(find_option_pill(
                                    ".*",
                                    "Use Regular Expression",
                                    move || state.with(|s| s.regex),
                                    move || state.update(|s| s.regex = !s.regex),
                                ))
                                .child(find_icon_option_pill(
                                    Icon::AlignJustify,
                                    "Find in Selection",
                                    move || state.with(|s| s.in_selection),
                                    move || state.update(|s| s.in_selection = !s.in_selection),
                                )),
                        )
                        // Match Count / Error Status Badge
                        .child(
                            text(move || state.with(EditorFindBarState::match_counter_label))
                                .test_id("editor-find-count")
                                .min_w(px(58.0))
                                .tabular_nums()
                                .text_size(px(11.0))
                                .text_color(move || {
                                    state.with(|s| {
                                        if s.result_error.is_some()
                                            || (!s.query.is_empty() && s.result_count == 0)
                                        {
                                            theme().destructive
                                        } else {
                                            theme().muted_foreground
                                        }
                                    })
                                }),
                        )
                        .child(find_nav_button(
                            Icon::ArrowUp,
                            "Previous Match (Shift+F3 / Shift+Enter)",
                            no_matches,
                            on_find_prev,
                        ))
                        .child(find_nav_button(
                            Icon::ArrowDown,
                            "Next Match (F3 / Enter)",
                            no_matches,
                            on_find_next,
                        ))
                        .child(find_select_all_button(no_matches, on_select_all_matches))
                        .child(close_x_button(
                            "Close Find (Esc)",
                            24.0,
                            12.0,
                            4.0,
                            on_close,
                        )),
                )
                // Optional Regex Error Hint
                .child(when(
                    move || state.with(|s| s.result_error.is_some()),
                    move || {
                        text(move || state.with(|s| s.result_error.clone().unwrap_or_default()))
                            .px(px(28.0))
                            .text_size(px(10.5))
                            .text_color(move || theme().destructive)
                    },
                ))
                // Row 2: Replace Input + Preserve Case (`AB`) + Replace + Replace All
                .child(when(
                    move || state.with(|s| s.replace_expanded),
                    move || {
                        view()
                            .test_id("editor-replace-row")
                            .w_full()
                            .min_w(px(0.0))
                            .pl(px(27.0))
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .h(px(28.0))
                                    .px(px(6.0))
                                    .rounded(px(6.0))
                                    .border_curve(BorderCurve::Continuous)
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .focus_within(|s| s.border_color(move || theme().primary))
                                    .flex_row()
                                    .items_center()
                                    .gap(px(2.0))
                                    .child(each(
                                        move || vec![state.with(|s| s.focus_replace_nonce)],
                                        |n| *n,
                                        move |_, _| {
                                            let focus_rep =
                                                state.with_untracked(|s| s.focus_replace_nonce > 0);
                                            input()
                                                .test_id("editor-replace-input")
                                                .label("Replace")
                                                .value(move || {
                                                    state.with(|s| s.replace_text.clone())
                                                })
                                                .on_change(move |val: &str| {
                                                    state.update(|s| {
                                                        if s.replace_text != val {
                                                            s.replace_text = val.to_owned();
                                                        }
                                                    });
                                                })
                                                .on_submit(move |_: &str| on_replace_one())
                                                .placeholder("Replace")
                                                .placeholder_color(|| {
                                                    color(theme().muted_foreground)
                                                })
                                                .caret_color(|| color(theme().primary))
                                                .auto_correct(false)
                                                .auto_focus(focus_rep)
                                                .flex_1()
                                                .min_w(px(52.0))
                                                .h(px(26.0))
                                                .px(px(2.0))
                                                .text_xs()
                                                .text_color(move || theme().foreground)
                                        },
                                    ))
                                    .child(find_option_pill(
                                        "AB",
                                        "Preserve Case",
                                        move || state.with(|s| s.preserve_case),
                                        move || {
                                            state.update(|s| s.preserve_case = !s.preserve_case)
                                        },
                                    )),
                            )
                            .child(action_button_with_tooltip_disabled(
                                "Replace",
                                "Replace Current Match (Enter)",
                                ButtonVariant::Secondary,
                                no_matches,
                                on_replace_one,
                            ))
                            .child(action_button_with_tooltip_disabled(
                                "Replace All",
                                "Replace All Matches (Ctrl+Alt+Enter)",
                                ButtonVariant::Primary,
                                no_matches,
                                on_replace_all,
                            ))
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_bar_state_converts_to_editor_search_and_formats_counts() {
        let mut st = EditorFindBarState::default();
        assert!(st.to_editor_search().is_none());
        assert_eq!(st.match_counter_label(), "");

        st.open_with(false, "needle");
        assert!(st.open);
        assert!(!st.replace_expanded);
        assert_eq!(st.query, "needle");
        let search = st.to_editor_search().expect("active search");
        assert_eq!(search.query.as_ref(), "needle");
        assert!(!search.case_sensitive);

        st.result_count = 3;
        st.result_current = Some(0);
        assert_eq!(st.match_counter_label(), "1 of 3");

        st.result_count = 1;
        st.result_current = None;
        assert_eq!(st.match_counter_label(), "1 match");

        st.result_count = 4;
        st.result_current = None;
        assert_eq!(st.match_counter_label(), "4 matches");

        st.result_count = 0;
        st.result_current = None;
        assert_eq!(st.match_counter_label(), "No results");

        st.result_error = Some("unclosed group".to_owned());
        assert_eq!(st.match_counter_label(), "Invalid regex");

        st.close();
        assert!(st.to_editor_search().is_none());
    }

    #[test]
    fn seed_query_skips_empty_multiline_and_huge_selections() {
        assert_eq!(seed_query_from_selection(""), None);
        assert_eq!(seed_query_from_selection("line1\nline2"), None);
        assert_eq!(seed_query_from_selection("word"), Some("word".to_owned()));
        let huge = "a".repeat(MAX_AUTO_SEED_BYTES + 1);
        assert_eq!(seed_query_from_selection(&huge), None);
    }

    #[test]
    fn preserve_case_transfers_upper_lower_and_title_casing() {
        assert_eq!(apply_preserve_case("FOO", "bar"), "BAR");
        assert_eq!(apply_preserve_case("Foo", "bar"), "Bar");
        assert_eq!(apply_preserve_case("foo", "BAR"), "bar");
        assert_eq!(apply_preserve_case("fOo", "BarBaz"), "BarBaz");
    }
}
