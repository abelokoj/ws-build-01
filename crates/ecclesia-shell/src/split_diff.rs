//! Interactive side-by-side Split Diff engine and modal UI (Atom `split-diff` & Zed parity).
//!
//! Compares any two text sources (`Git HEAD`, `Saved Disk`, `Open Tab`, or `Clipboard`),
//! aligns line-level hunks side by side via [`crate::inline_diff::compute_detailed_diff_hunks`],
//! computes UTF-8-safe intra-line changed spans on modified line pairs, tracks hunk row anchors
//! for instant Prev/Next navigation, and renders a synchronized `1040 px × 640 px` two-column
//! comparison modal.

#![forbid(unsafe_code)]

use ecclesia_ui::controls::{
    ButtonVariant, action_button_with_tooltip, action_button_with_tooltip_disabled, bar_tooltip,
    close_action_button, keycap, pill_badge,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::AdaptiveColor;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::inline_diff::{
    compute_detailed_diff_hunks, diff_added_color, diff_deleted_color, diff_modified_color,
    split_lines_logical,
};
use crate::mini_animate::{MotionMode, modal_enter_motion};

/// Comparison baseline source displayed on the left side of the Split Diff modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SplitDiffSource {
    /// Compare the active buffer against the file's Git `HEAD` blob.
    #[default]
    GitHead,
    /// Compare the active buffer against the last saved version on disk.
    SavedDisk,
    /// Compare the active buffer against another currently open editor tab.
    OtherTab,
    /// Compare the active buffer against the current system clipboard text.
    Clipboard,
}

impl SplitDiffSource {
    /// All supported split-diff baseline sources in left-to-right pill order.
    pub const ALL: [Self; 4] = [
        Self::GitHead,
        Self::SavedDisk,
        Self::OtherTab,
        Self::Clipboard,
    ];

    /// Human-readable label shown on the source selector pills.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::GitHead => "vs Git HEAD",
            Self::SavedDisk => "vs Saved Disk",
            Self::OtherTab => "vs Open Tab",
            Self::Clipboard => "vs Clipboard",
        }
    }
}

/// Visual and semantic classification of a single synchronized row in [`SplitDiffDocument`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SplitRowKind {
    /// Unchanged context line present on both sides.
    Context,
    /// Line present only on the right (current) side.
    Added,
    /// Line present only on the left (baseline) side.
    Removed,
    /// Paired line modified between left and right sides, with optional intra-line highlight spans.
    Modified,
}

/// UTF-8 byte range highlighting the exact changed substring within a modified line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InlineChangeSpan {
    /// Inclusive starting byte offset (always on a valid UTF-8 character boundary).
    pub start_byte: usize,
    /// Exclusive ending byte offset (always on a valid UTF-8 character boundary).
    pub end_byte: usize,
}

/// Single synchronized left/right row in a side-by-side [`SplitDiffDocument`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDiffRow {
    /// Semantic kind of this row (`Context`, `Added`, `Removed`, or `Modified`).
    pub kind: SplitRowKind,
    /// 1-based line number on the left side (`None` for pure right-side additions).
    pub left_line: Option<u32>,
    /// 1-based line number on the right side (`None` for pure left-side removals).
    pub right_line: Option<u32>,
    /// Line text on the left side (empty when `left_line` is `None`).
    pub left_text: String,
    /// Line text on the right side (empty when `right_line` is `None`).
    pub right_text: String,
    /// Optional intra-line changed byte span within [`Self::left_text`].
    pub left_highlight: Option<InlineChangeSpan>,
    /// Optional intra-line changed byte span within [`Self::right_text`].
    pub right_highlight: Option<InlineChangeSpan>,
}

/// Complete side-by-side comparison document rendered by [`split_diff_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SplitDiffDocument {
    /// Header label for the left (baseline) column.
    pub left_title: String,
    /// Header label for the right (current) column.
    pub right_title: String,
    /// Synchronized side-by-side rows.
    pub rows: Vec<SplitDiffRow>,
    /// Row indices inside [`Self::rows`] where each diff hunk begins (for Prev/Next hunk jumps).
    pub hunk_row_indices: Vec<usize>,
    /// Total count of added or right-side modified lines.
    pub added_lines: usize,
    /// Total count of removed or left-side modified lines.
    pub removed_lines: usize,
}

/// Reactive state backing [`split_diff_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SplitDiffModalState {
    /// Whether the Split Diff modal is currently visible.
    pub open: bool,
    /// Active left-side comparison source (`GitHead`, `SavedDisk`, `OtherTab`, or `Clipboard`).
    pub source: SplitDiffSource,
    /// Available other open tabs `(tab_id, title)` shown when `source == SplitDiffSource::OtherTab`.
    pub other_tab_options: Vec<(u64, String)>,
    /// Currently selected other tab identifier when `source == SplitDiffSource::OtherTab`.
    pub selected_other_tab: Option<u64>,
    /// Zero-based index of the currently focused hunk inside `doc.hunk_row_indices`.
    pub active_hunk: usize,
    /// Computed side-by-side diff document.
    pub doc: SplitDiffDocument,
}

impl SplitDiffModalState {
    /// Returns the row index inside `doc.rows` corresponding to [`Self::active_hunk`], if any.
    #[must_use]
    pub fn active_hunk_row(&self) -> Option<usize> {
        if self.doc.hunk_row_indices.is_empty() {
            return None;
        }
        let clamped = self.active_hunk.min(self.doc.hunk_row_indices.len() - 1);
        self.doc.hunk_row_indices.get(clamped).copied()
    }
}

/// User actions emitted by [`split_diff_modal_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SplitDiffAction {
    /// Switch the left-side comparison source mode.
    SelectSource(SplitDiffSource),
    /// Choose a specific open tab ID to compare against when `OtherTab` is active.
    SelectOtherTab(u64),
    /// Jump to the previous hunk in the comparison.
    PrevHunk,
    /// Jump to the next hunk in the comparison.
    NextHunk,
    /// Swap left and right comparison sides.
    SwapSides,
    /// Restore the left-side baseline text into the right-side active editor buffer.
    ApplyLeftToRight,
    /// Dismiss the Split Diff modal.
    Close,
}

/// Computes a synchronized side-by-side [`SplitDiffDocument`] comparing `left_text` and
/// `right_text`.
///
/// Uses [`compute_detailed_diff_hunks`] for line alignment, pairs overlapping removed/added
/// lines into [`SplitRowKind::Modified`] rows with UTF-8-safe intra-line [`InlineChangeSpan`]
/// highlights, records the starting row index of every hunk in `hunk_row_indices`, and tallies
/// `added_lines` and `removed_lines`.
#[must_use]
pub fn compute_split_diff(
    left_title: impl Into<String>,
    left_text: &str,
    right_title: impl Into<String>,
    right_text: &str,
) -> SplitDiffDocument {
    let left_lines = split_lines_logical(left_text);
    let right_lines = split_lines_logical(right_text);
    let hunks = compute_detailed_diff_hunks(left_text, right_text);

    let mut rows = Vec::with_capacity(left_lines.len().max(right_lines.len()));
    let mut hunk_row_indices = Vec::with_capacity(hunks.len());
    let mut added_lines = 0usize;
    let mut removed_lines = 0usize;

    let mut left_cur = 0usize;
    let mut right_cur = 0usize;

    for hunk in &hunks {
        let old_start = hunk.old_start_0based().min(left_lines.len());
        let old_end = old_start
            .saturating_add(usize::try_from(hunk.old_count).unwrap_or(0))
            .min(left_lines.len());
        let new_start = hunk.new_start_0based().min(right_lines.len());
        let new_end = new_start
            .saturating_add(usize::try_from(hunk.new_count).unwrap_or(0))
            .min(right_lines.len());

        // Emit unchanged context lines before this hunk.
        while left_cur < old_start && right_cur < new_start {
            rows.push(SplitDiffRow {
                kind: SplitRowKind::Context,
                left_line: Some(u32::try_from(left_cur + 1).unwrap_or(u32::MAX)),
                right_line: Some(u32::try_from(right_cur + 1).unwrap_or(u32::MAX)),
                left_text: left_lines[left_cur].clone(),
                right_text: right_lines[right_cur].clone(),
                left_highlight: None,
                right_highlight: None,
            });
            left_cur += 1;
            right_cur += 1;
        }

        hunk_row_indices.push(rows.len());

        let old_slice = &left_lines[old_start..old_end];
        let new_slice = &right_lines[new_start..new_end];
        let paired = old_slice.len().min(new_slice.len());

        // Paired modified lines with intra-line changed spans.
        for i in 0..paired {
            let (left_hl, right_hl) = compute_inline_change_spans(&old_slice[i], &new_slice[i]);
            rows.push(SplitDiffRow {
                kind: SplitRowKind::Modified,
                left_line: Some(u32::try_from(old_start + i + 1).unwrap_or(u32::MAX)),
                right_line: Some(u32::try_from(new_start + i + 1).unwrap_or(u32::MAX)),
                left_text: old_slice[i].clone(),
                right_text: new_slice[i].clone(),
                left_highlight: left_hl,
                right_highlight: right_hl,
            });
            removed_lines += 1;
            added_lines += 1;
        }

        // Unpaired removed lines (left side only).
        for (offset, left_line_text) in old_slice.iter().enumerate().skip(paired) {
            rows.push(SplitDiffRow {
                kind: SplitRowKind::Removed,
                left_line: Some(u32::try_from(old_start + offset + 1).unwrap_or(u32::MAX)),
                right_line: None,
                left_text: left_line_text.clone(),
                right_text: String::new(),
                left_highlight: None,
                right_highlight: None,
            });
            removed_lines += 1;
        }

        // Unpaired added lines (right side only).
        for (offset, right_line_text) in new_slice.iter().enumerate().skip(paired) {
            rows.push(SplitDiffRow {
                kind: SplitRowKind::Added,
                left_line: None,
                right_line: Some(u32::try_from(new_start + offset + 1).unwrap_or(u32::MAX)),
                left_text: String::new(),
                right_text: right_line_text.clone(),
                left_highlight: None,
                right_highlight: None,
            });
            added_lines += 1;
        }

        left_cur = old_end;
        right_cur = new_end;
    }

    // Emit trailing unchanged context lines after the final hunk.
    while left_cur < left_lines.len() && right_cur < right_lines.len() {
        rows.push(SplitDiffRow {
            kind: SplitRowKind::Context,
            left_line: Some(u32::try_from(left_cur + 1).unwrap_or(u32::MAX)),
            right_line: Some(u32::try_from(right_cur + 1).unwrap_or(u32::MAX)),
            left_text: left_lines[left_cur].clone(),
            right_text: right_lines[right_cur].clone(),
            left_highlight: None,
            right_highlight: None,
        });
        left_cur += 1;
        right_cur += 1;
    }

    SplitDiffDocument {
        left_title: left_title.into(),
        right_title: right_title.into(),
        rows,
        hunk_row_indices,
        added_lines,
        removed_lines,
    }
}

/// Computes the exact changed UTF-8 byte spans `(left_span, right_span)` for a modified line pair
/// by trimming the maximal common character prefix and suffix.
#[must_use]
fn compute_inline_change_spans(
    left: &str,
    right: &str,
) -> (Option<InlineChangeSpan>, Option<InlineChangeSpan>) {
    if left == right {
        return (None, None);
    }

    let mut prefix_bytes = 0usize;
    for (lc, rc) in left.chars().zip(right.chars()) {
        if lc == rc {
            prefix_bytes += lc.len_utf8();
        } else {
            break;
        }
    }

    let left_rem = &left[prefix_bytes..];
    let right_rem = &right[prefix_bytes..];

    let mut suffix_bytes = 0usize;
    for (lc, rc) in left_rem.chars().rev().zip(right_rem.chars().rev()) {
        if lc == rc {
            suffix_bytes += lc.len_utf8();
        } else {
            break;
        }
    }

    let left_end = left.len().saturating_sub(suffix_bytes);
    let right_end = right.len().saturating_sub(suffix_bytes);

    let left_span = (prefix_bytes < left_end).then_some(InlineChangeSpan {
        start_byte: prefix_bytes,
        end_byte: left_end,
    });
    let right_span = (prefix_bytes < right_end).then_some(InlineChangeSpan {
        start_byte: prefix_bytes,
        end_byte: right_end,
    });

    (left_span, right_span)
}

/// Renders the centered `1040 px × 640 px` interactive side-by-side Split Diff modal with a
/// dimmed click-outside backdrop, source selector pills, optional Open Tab selector row,
/// hunk navigation, side swap, baseline restore, and a single synchronized scrollable
/// two-column diff table with intra-line changed substring highlights.
pub(crate) fn split_diff_modal_view(
    state: Signal<SplitDiffModalState>,
    on_action: impl Fn(SplitDiffAction) + Copy + 'static,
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
        move |_| on_action(SplitDiffAction::Close),
    );

    let modal_motion = modal_enter_motion(MotionMode::resolve(true, false, reduce_motion()));

    view()
        .absolute()
        .inset_0()
        .bg(hsla(0.0, 0.0, 0.0, 0.42))
        .items_center()
        .justify_center()
        .child(
            button()
                .accessibility_label("Dismiss Split Diff Modal")
                .on_press(move || on_action(SplitDiffAction::Close))
                .absolute()
                .inset_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("split-diff-modal")
                .w(px(1040.0))
                .h(px(640.0))
                .rounded(px(12.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .flex_col()
                .overflow_hidden()
                // 1. Header Bar: Title + Source Mode Pills + Summary Badge + Close
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(icon_view(Icon::LayoutGrid, 15.0))
                        .child(
                            text("Split Diff")
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(split_source_pills(state, on_action))
                        .child(view().flex_1())
                        .child(diff_summary_badge(state))
                        .child(close_action_button(
                            "Close",
                            "Close Split Diff Modal (Esc)",
                            move || on_action(SplitDiffAction::Close),
                        )),
                )
                // 2. Optional Open Tab Selector Row (shown only when `SplitDiffSource::OtherTab`)
                .child(when(
                    move || state.with(|s| s.source == SplitDiffSource::OtherTab),
                    move || other_tab_selector_bar(state, on_action),
                ))
                // 3. Action Toolbar Row: Hunk Navigation + Swap + Restore Left to Buffer
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(7.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().card)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(action_button_with_tooltip_disabled(
                            "Prev Hunk",
                            "Jump to previous diff hunk",
                            ButtonVariant::Secondary,
                            move || state.with(|s| s.doc.hunk_row_indices.is_empty()),
                            move || on_action(SplitDiffAction::PrevHunk),
                        ))
                        .child(action_button_with_tooltip_disabled(
                            "Next Hunk",
                            "Jump to next diff hunk",
                            ButtonVariant::Secondary,
                            move || state.with(|s| s.doc.hunk_row_indices.is_empty()),
                            move || on_action(SplitDiffAction::NextHunk),
                        ))
                        .child(pill_badge(move || {
                            state.with(|s| {
                                let total = s.doc.hunk_row_indices.len();
                                if total == 0 {
                                    "Files identical".to_owned()
                                } else {
                                    let current = s.active_hunk.min(total - 1) + 1;
                                    format!("Hunk {current} / {total}")
                                }
                            })
                        }))
                        .child(view().flex_1())
                        .child(action_button_with_tooltip(
                            "Swap",
                            "Swap left and right comparison panes",
                            ButtonVariant::Secondary,
                            move || on_action(SplitDiffAction::SwapSides),
                        ))
                        .child(action_button_with_tooltip_disabled(
                            "Restore Left to Buffer",
                            "Replace the right-side editor buffer with the left-side baseline text",
                            ButtonVariant::Primary,
                            move || state.with(|s| s.doc.hunk_row_indices.is_empty()),
                            move || on_action(SplitDiffAction::ApplyLeftToRight),
                        )),
                )
                // 4. Synchronized Two-Column File Title Header (`left_title` | `right_title`)
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .bg(move || theme().sidebar)
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .border_r_1()
                                .border_color(move || theme().border)
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .overflow_hidden()
                                .child(icon_view(Icon::FileText, 12.0))
                                .child(
                                    text(move || {
                                        state.with(|s| {
                                            if s.doc.left_title.trim().is_empty() {
                                                "Baseline (Left)".to_owned()
                                            } else {
                                                s.doc.left_title.clone()
                                            }
                                        })
                                    })
                                    .text_xs()
                                    .number_of_lines(1)
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .overflow_hidden()
                                .child(icon_view(Icon::FileText, 12.0))
                                .child(
                                    text(move || {
                                        state.with(|s| {
                                            if s.doc.right_title.trim().is_empty() {
                                                "Current Buffer (Right)".to_owned()
                                            } else {
                                                s.doc.right_title.clone()
                                            }
                                        })
                                    })
                                    .text_xs()
                                    .number_of_lines(1)
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                                ),
                        ),
                )
                // 5. Synchronized Single-Scroll Side-by-Side Table
                .child(
                    scroll()
                        .smooth_wheel(true)
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .bg(move || theme().background)
                        .child(
                            view()
                                .w_full()
                                .flex_col()
                                .child(when(
                                    move || state.with(|s| s.doc.rows.is_empty()),
                                    move || {
                                        view().p(px(20.0)).items_center().justify_center().child(
                                            text("Both compared sources are empty.")
                                                .text_xs()
                                                .text_color(move || theme().muted_foreground),
                                        )
                                    },
                                ))
                                .child(each(
                                    move || {
                                        state.with(|s| {
                                            s.doc.rows.iter().cloned().enumerate().collect::<Vec<(
                                                usize,
                                                SplitDiffRow,
                                            )>>(
                                            )
                                        })
                                    },
                                    |(idx, row)| {
                                        format!(
                                            "{idx}:{:?}:{:?}:{:?}:{:?}:{:?}:{}|{}",
                                            row.kind,
                                            row.left_line,
                                            row.right_line,
                                            row.left_highlight
                                                .map(|sp| (sp.start_byte, sp.end_byte)),
                                            row.right_highlight
                                                .map(|sp| (sp.start_byte, sp.end_byte)),
                                            row.left_text,
                                            row.right_text
                                        )
                                    },
                                    move |row_sig, _| {
                                        let (row_idx, row) = row_sig.get_untracked();
                                        split_diff_table_row(state, row_idx, row)
                                    },
                                )),
                        ),
                )
                // 6. Footer Keybinding & Stats Strip
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || theme().sidebar)
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(keycap("Esc"))
                        .child(
                            text("Close")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            text(move || {
                                state.with(|s| {
                                    format!(
                                        "{} rows | {} hunks | +{} / -{}",
                                        s.doc.rows.len(),
                                        s.doc.hunk_row_indices.len(),
                                        s.doc.added_lines,
                                        s.doc.removed_lines
                                    )
                                })
                            })
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
}

/// Renders the source mode pills (`vs Git HEAD`, `vs Saved Disk`, `vs Open Tab`, `vs Clipboard`).
fn split_source_pills(
    state: Signal<SplitDiffModalState>,
    on_action: impl Fn(SplitDiffAction) + Copy + 'static,
) -> impl IntoElement {
    let mut row = view().flex_row().items_center().gap_1();
    for source in SplitDiffSource::ALL {
        let hovered = signal(false);
        let is_active = move || state.with(|s| s.source == source);
        row = row.child(
            button()
                .accessibility_label(source.label())
                .tooltip(bar_tooltip(source.label()))
                .selected(is_active)
                .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                .on_press(move || on_action(SplitDiffAction::SelectSource(source)))
                .cursor(Cursor::Pointer)
                .h(px(26.0))
                .px(px(9.0))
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
                .items_center()
                .justify_center()
                .child(
                    text(source.label())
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

/// Renders the semantic `+N / -M` summary badge in the Split Diff modal header.
fn diff_summary_badge(state: Signal<SplitDiffModalState>) -> impl IntoElement {
    view()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            text(move || state.with(|s| format!("+{}", s.doc.added_lines)))
                .text_xs()
                .font_family(DEFAULT_CODE_FONT_STACK)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(diff_added_color),
        )
        .child(
            text("/")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(move || state.with(|s| format!("-{}", s.doc.removed_lines)))
                .text_xs()
                .font_family(DEFAULT_CODE_FONT_STACK)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(diff_deleted_color),
        )
}

/// Renders the Open Tab selector bar shown when `SplitDiffSource::OtherTab` is selected.
fn other_tab_selector_bar(
    state: Signal<SplitDiffModalState>,
    on_action: impl Fn(SplitDiffAction) + Copy + 'static,
) -> impl IntoElement {
    view()
        .px(px(14.0))
        .py(px(6.0))
        .bg(move || theme().muted)
        .border_b_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            text("Compare with tab:")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().muted_foreground),
        )
        .child(when(
            move || state.with(|s| s.other_tab_options.is_empty()),
            move || {
                text("No other open tabs available.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(each(
            move || state.with(|s| s.other_tab_options.clone()),
            |(tab_id, title)| format!("{tab_id}:{title}"),
            move |item_sig, _| {
                let (tab_id, title) = item_sig.get_untracked();
                let hovered = signal(false);
                let is_active = move || state.with(|s| s.selected_other_tab == Some(tab_id));
                button()
                    .accessibility_label(format!("Compare with tab {title}"))
                    .selected(is_active)
                    .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                    .on_press(move || on_action(SplitDiffAction::SelectOtherTab(tab_id)))
                    .cursor(Cursor::Pointer)
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(5.0))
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
                            theme().card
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
                    .items_center()
                    .justify_center()
                    .child(
                        text(title)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if is_active() {
                                    theme().primary_foreground
                                } else if hovered.get() {
                                    theme().accent_foreground
                                } else {
                                    theme().foreground
                                }
                            }),
                    )
            },
        ))
}

/// Renders one synchronized two-column row inside the Split Diff table.
fn split_diff_table_row(
    state: Signal<SplitDiffModalState>,
    row_idx: usize,
    row: SplitDiffRow,
) -> impl IntoElement {
    let kind = row.kind;

    let left_marker = match kind {
        SplitRowKind::Removed => "-",
        SplitRowKind::Modified => "~",
        SplitRowKind::Context | SplitRowKind::Added => " ",
    };
    let right_marker = match kind {
        SplitRowKind::Added => "+",
        SplitRowKind::Modified => "~",
        SplitRowKind::Context | SplitRowKind::Removed => " ",
    };

    view()
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(move || {
            if state.with(|s| s.active_hunk_row() == Some(row_idx)) {
                theme().primary
            } else {
                theme().border.opacity(0.35)
            }
        })
        // Active hunk left indicator bar
        .child(view().w(px(3.0)).flex_shrink(0.0).bg(move || {
            if state.with(|s| s.active_hunk_row() == Some(row_idx)) {
                theme().primary
            } else {
                match kind {
                    SplitRowKind::Context => AdaptiveColor::TRANSPARENT,
                    SplitRowKind::Added => diff_added_color(),
                    SplitRowKind::Removed => diff_deleted_color(),
                    SplitRowKind::Modified => diff_modified_color(),
                }
            }
        }))
        // Left Column (Baseline)
        .child(split_pane_cell(
            row.left_line,
            left_marker,
            row.left_text,
            row.left_highlight,
            kind,
            true,
        ))
        // Right Column (Current)
        .child(split_pane_cell(
            row.right_line,
            right_marker,
            row.right_text,
            row.right_highlight,
            kind,
            false,
        ))
}

/// Renders either the left (`is_left = true`) or right (`is_left = false`) cell of a diff row,
/// including its line-number gutter, change marker, row tint, and optional intra-line highlight span.
fn split_pane_cell(
    line_num: Option<u32>,
    marker: &'static str,
    line_text: String,
    highlight: Option<InlineChangeSpan>,
    kind: SplitRowKind,
    is_left: bool,
) -> impl IntoElement {
    let line_label = line_num
        .map(|n| format!("{n:>4}"))
        .unwrap_or_else(|| "    ".to_owned());

    let mut cell = view()
        .flex_1()
        .min_w(px(0.0))
        .px(px(6.0))
        .py(px(2.5))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .overflow_hidden()
        .bg(move || cell_background(kind, is_left));

    if is_left {
        cell = cell.border_r_1().border_color(move || theme().border);
    }

    cell.child(
        view().w(px(36.0)).flex_shrink(0.0).child(
            text(line_label)
                .text_size(px(11.0))
                .font_family(DEFAULT_CODE_FONT_STACK)
                .text_color(move || theme().muted_foreground),
        ),
    )
    .child(
        view().w(px(12.0)).flex_shrink(0.0).child(
            text(marker)
                .text_size(px(11.0))
                .font_family(DEFAULT_CODE_FONT_STACK)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || marker_color(kind, is_left)),
        ),
    )
    .child(highlighted_code_text(line_text, highlight, is_left))
}

/// Resolves the background tint for a left or right diff table cell.
#[must_use]
fn cell_background(kind: SplitRowKind, is_left: bool) -> AdaptiveColor {
    match (kind, is_left) {
        (SplitRowKind::Context, _) => AdaptiveColor::TRANSPARENT,
        (SplitRowKind::Added, true) | (SplitRowKind::Removed, false) => theme().muted.opacity(0.45),
        (SplitRowKind::Added, false) => diff_added_color().opacity(0.13),
        (SplitRowKind::Removed, true) => diff_deleted_color().opacity(0.13),
        (SplitRowKind::Modified, true) => diff_deleted_color().opacity(0.10),
        (SplitRowKind::Modified, false) => diff_added_color().opacity(0.10),
    }
}

/// Resolves the gutter marker (`+`, `-`, `~`) foreground accent for a cell.
#[must_use]
fn marker_color(kind: SplitRowKind, is_left: bool) -> AdaptiveColor {
    match (kind, is_left) {
        (SplitRowKind::Added, false) => diff_added_color(),
        (SplitRowKind::Removed, true) => diff_deleted_color(),
        (SplitRowKind::Modified, _) => diff_modified_color(),
        _ => theme().muted_foreground,
    }
}

/// Renders monospace code text, optionally wrapping a UTF-8 byte [`InlineChangeSpan`] in a
/// high-contrast tinted highlight pill so the exact modified substring stands out immediately.
fn highlighted_code_text(
    line_text: String,
    highlight: Option<InlineChangeSpan>,
    is_left: bool,
) -> impl IntoElement {
    let mut row = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .overflow_hidden();

    if line_text.is_empty() {
        return row.child(
            text(" ")
                .text_xs()
                .font_family(DEFAULT_CODE_FONT_STACK)
                .text_color(move || theme().foreground),
        );
    }

    if let Some(span) = highlight
        && span.start_byte < span.end_byte
        && span.end_byte <= line_text.len()
        && line_text.is_char_boundary(span.start_byte)
        && line_text.is_char_boundary(span.end_byte)
    {
        let before = line_text[..span.start_byte].to_owned();
        let changed = line_text[span.start_byte..span.end_byte].to_owned();
        let after = line_text[span.end_byte..].to_owned();

        if !before.is_empty() {
            row = row.child(
                text(before)
                    .text_xs()
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .text_color(move || theme().foreground),
            );
        }

        row = row.child(
            view()
                .rounded(px(3.0))
                .px(px(1.5))
                .bg(move || {
                    if is_left {
                        diff_deleted_color().opacity(0.30)
                    } else {
                        diff_added_color().opacity(0.30)
                    }
                })
                .child(
                    text(changed)
                        .text_xs()
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
        );

        if !after.is_empty() {
            row = row.child(
                text(after)
                    .text_xs()
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .text_color(move || theme().foreground),
            );
        }

        return row;
    }

    row.child(
        text(line_text)
            .text_xs()
            .font_family(DEFAULT_CODE_FONT_STACK)
            .text_color(move || theme().foreground),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_documents_produce_only_context_rows_and_no_hunks() {
        let src = "fn main() {\n    println!(\"hi\");\n}\n";
        let doc = compute_split_diff("HEAD", src, "Buffer", src);

        assert_eq!(doc.left_title, "HEAD");
        assert_eq!(doc.right_title, "Buffer");
        assert_eq!(doc.rows.len(), 3);
        assert!(doc.rows.iter().all(|r| r.kind == SplitRowKind::Context));
        assert!(doc.hunk_row_indices.is_empty());
        assert_eq!(doc.added_lines, 0);
        assert_eq!(doc.removed_lines, 0);
        assert_eq!(doc.rows[0].left_line, Some(1));
        assert_eq!(doc.rows[0].right_line, Some(1));
    }

    #[test]
    fn added_removed_and_modified_rows_align_with_accurate_counts() {
        let left = "a\nold_line\nc\nremoved_only\ne\n";
        let right = "a\nnew_line\nadded_extra\nc\ne\n";
        let doc = compute_split_diff("Left", left, "Right", right);

        // Expect 2 hunks:
        // Hunk 0 at row 1: Modified ("old_line" -> "new_line") + Added ("added_extra")
        // Hunk 1 at row 4: Removed ("removed_only")
        assert_eq!(doc.hunk_row_indices, vec![1, 4]);
        assert_eq!(doc.added_lines, 2);
        assert_eq!(doc.removed_lines, 2);

        assert_eq!(doc.rows[0].kind, SplitRowKind::Context);
        assert_eq!(doc.rows[1].kind, SplitRowKind::Modified);
        assert_eq!(doc.rows[1].left_line, Some(2));
        assert_eq!(doc.rows[1].right_line, Some(2));

        assert_eq!(doc.rows[2].kind, SplitRowKind::Added);
        assert_eq!(doc.rows[2].left_line, None);
        assert_eq!(doc.rows[2].right_line, Some(3));
        assert_eq!(doc.rows[2].right_text, "added_extra");

        assert_eq!(doc.rows[3].kind, SplitRowKind::Context);
        assert_eq!(doc.rows[3].left_text, "c");

        assert_eq!(doc.rows[4].kind, SplitRowKind::Removed);
        assert_eq!(doc.rows[4].left_line, Some(4));
        assert_eq!(doc.rows[4].right_line, None);
        assert_eq!(doc.rows[4].left_text, "removed_only");

        assert_eq!(doc.rows[5].kind, SplitRowKind::Context);
        assert_eq!(doc.rows[5].left_text, "e");
    }

    #[test]
    fn modified_rows_compute_exact_utf8_safe_inline_change_spans() {
        let left = "let count = 1; // αβ\n";
        let right = "let count = 42; // αβ\n";
        let doc = compute_split_diff("L", left, "R", right);

        assert_eq!(doc.rows.len(), 1);
        let row = &doc.rows[0];
        assert_eq!(row.kind, SplitRowKind::Modified);

        let left_span = row.left_highlight.expect("left changed span");
        let right_span = row.right_highlight.expect("right changed span");
        assert_eq!(
            &row.left_text[left_span.start_byte..left_span.end_byte],
            "1"
        );
        assert_eq!(
            &row.right_text[right_span.start_byte..right_span.end_byte],
            "42"
        );

        // Pure intra-line insertion yields None on left and exact inserted substring on right.
        let doc_ins = compute_split_diff("L", "hello world\n", "R", "hello rust world\n");
        assert_eq!(doc_ins.rows[0].left_highlight, None);
        let r_span = doc_ins.rows[0]
            .right_highlight
            .expect("right inserted span");
        assert_eq!(
            &doc_ins.rows[0].right_text[r_span.start_byte..r_span.end_byte],
            "rust "
        );

        // Multi-byte UTF-8 boundary test.
        let doc_utf8 = compute_split_diff("L", "α = 10 β\n", "R", "α = 20 β\n");
        let l_u = doc_utf8.rows[0].left_highlight.expect("left utf8 span");
        let r_u = doc_utf8.rows[0].right_highlight.expect("right utf8 span");
        assert_eq!(
            &doc_utf8.rows[0].left_text[l_u.start_byte..l_u.end_byte],
            "1"
        );
        assert_eq!(
            &doc_utf8.rows[0].right_text[r_u.start_byte..r_u.end_byte],
            "2"
        );
    }

    #[test]
    fn active_hunk_row_clamps_safely_and_handles_empty() {
        let mut modal = SplitDiffModalState::default();
        assert_eq!(modal.active_hunk_row(), None);

        modal.doc = compute_split_diff("L", "a\nb\nc\nd\n", "R", "a\nB\nc\nD\n");
        assert_eq!(modal.doc.hunk_row_indices, vec![1, 3]);
        modal.active_hunk = 0;
        assert_eq!(modal.active_hunk_row(), Some(1));
        modal.active_hunk = 1;
        assert_eq!(modal.active_hunk_row(), Some(3));
        modal.active_hunk = 99;
        assert_eq!(modal.active_hunk_row(), Some(3));
    }
}
