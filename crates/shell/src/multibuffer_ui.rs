//! Editable Multibuffers across Workspace Search, Git Diffs, and Diagnostics/TODOs.
//!
//! Projects non-contiguous code excerpts from multiple workspace files into a single continuous,
//! scrollable, directly editable modal surface. Edits inside any excerpt card can be reverted
//! individually or spliced cleanly back onto disk (bottom-to-top per file, preserving `\r\n` vs
//! `\n` line endings and trailing newlines) with full content returned for live editor tab sync.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use ecclesia_ui::controls::{
    ButtonVariant, action_button, action_button_disabled, close_action_button, pill_badge,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, input, theme};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

use crate::cursor_motion::{MotionMode, modal_enter_motion};

/// Category of workspace excerpts currently projected into [`multibuffer_modal_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MultibufferSource {
    /// Excerpts gathered around workspace search / grep matches.
    #[default]
    WorkspaceSearch,
    /// Excerpts gathered around uncommitted Git hunks and modified files.
    GitModified,
    /// Excerpts gathered around compiler/LSP diagnostics and TODO comments.
    DiagnosticsAndTodos,
}

impl MultibufferSource {
    /// All source tabs in left-to-right display order.
    pub const ALL: [Self; 3] = [
        Self::WorkspaceSearch,
        Self::GitModified,
        Self::DiagnosticsAndTodos,
    ];

    /// Human-readable tab label rendered in the multibuffer header.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::WorkspaceSearch => "Search Excerpts",
            Self::GitModified => "Git Modified",
            Self::DiagnosticsAndTodos => "Diagnostics & TODOs",
        }
    }
}

/// Single editable file excerpt card hosted inside [`MultibufferModalState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultibufferExcerpt {
    /// Stable unique identifier for this excerpt card.
    pub id: usize,
    /// Absolute path on disk for write-back and jumping.
    pub file_path: PathBuf,
    /// Workspace-relative display path rendered in the card header.
    pub display_path: String,
    /// Inclusive 0-based first line index in the underlying file.
    pub start_line_0: u32,
    /// Inclusive 0-based last line index in the underlying file.
    pub end_line_0: u32,
    /// Short contextual badge (e.g. `"3 matches"`, `"Modified"`, `"ERROR"`).
    pub header_badge: String,
    /// Original excerpt text captured when the card was populated.
    pub original_text: String,
    /// Live editable text currently shown in the card's multi-line code editor.
    pub edited_text: String,
}

impl MultibufferExcerpt {
    /// Returns `true` when [`Self::edited_text`] differs from [`Self::original_text`].
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.original_text != self.edited_text
    }
}

/// Reactive view-model state backing [`multibuffer_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MultibufferModalState {
    /// Whether the editable multibuffer modal is currently visible.
    pub open: bool,
    /// Active source tab (`WorkspaceSearch`, `GitModified`, or `DiagnosticsAndTodos`).
    pub source: MultibufferSource,
    /// Optional custom modal title (defaults to `"Editable Multibuffer"` when empty).
    pub title: String,
    /// Optional search or filter query displayed as a header pill when non-empty.
    pub query: String,
    /// Ordered list of editable file excerpts projected into the multibuffer.
    pub excerpts: Vec<MultibufferExcerpt>,
}

impl MultibufferModalState {
    /// Number of excerpt cards containing unsaved modifications.
    #[must_use]
    pub fn dirty_count(&self) -> usize {
        self.excerpts.iter().filter(|e| e.is_dirty()).count()
    }

    /// Updates [`MultibufferExcerpt::edited_text`] for the excerpt matching `id`, if present.
    pub fn update_excerpt_text(&mut self, id: usize, text: String) {
        if let Some(excerpt) = self.excerpts.iter_mut().find(|e| e.id == id) {
            excerpt.edited_text = text;
        }
    }

    /// Reverts the excerpt matching `id` back to its [`MultibufferExcerpt::original_text`].
    pub fn revert_excerpt(&mut self, id: usize) {
        if let Some(excerpt) = self.excerpts.iter_mut().find(|e| e.id == id) {
            excerpt.edited_text.clone_from(&excerpt.original_text);
        }
    }
}

/// User actions emitted by [`multibuffer_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultibufferAction {
    /// Switch the active multibuffer source tab.
    SwitchSource(MultibufferSource),
    /// Update the live edited text for excerpt `id`.
    UpdateExcerptText {
        /// Excerpt identifier.
        id: usize,
        /// Full updated multi-line text inside the excerpt card.
        text: String,
    },
    /// Revert a single modified excerpt card back to its original text.
    RevertExcerpt(usize),
    /// Splice and save all dirty excerpts back to their underlying files on disk.
    SaveAllDirty,
    /// Open the underlying file in the main editor and reveal 0-based `line_0`.
    JumpToFile {
        /// File path to open.
        path: PathBuf,
        /// 0-based target line index.
        line_0: u32,
    },
    /// Dismiss the multibuffer modal.
    Close,
}

/// Extracts an inclusive window of lines centered on `center_line_0` with `context_lines` lines
/// above and below, returning `(start_line_0, end_line_0, excerpt_text)` with `\n`-normalized
/// line breaks for UI editing.
#[must_use]
pub fn extract_excerpt_lines(
    full_source: &str,
    center_line_0: u32,
    context_lines: u32,
) -> (u32, u32, String) {
    let (lines, _, _) = split_document_lines(full_source);
    if lines.is_empty() {
        return (0, 0, String::new());
    }

    let last_line_0 = u32::try_from(lines.len().saturating_sub(1)).unwrap_or(u32::MAX);
    let center = center_line_0.min(last_line_0);
    let start_line_0 = center.saturating_sub(context_lines);
    let end_line_0 = center.saturating_add(context_lines).min(last_line_0);

    let start_idx = start_line_0 as usize;
    let end_idx = end_line_0 as usize;
    let excerpt_text = lines[start_idx..=end_idx].join("\n");
    (start_line_0, end_line_0, excerpt_text)
}

/// Splices `replacement_excerpt` in place of the inclusive line range `start_line_0..=end_line_0`
/// inside `full_source`, preserving untouched lines before and after as well as the document's
/// original `\r\n` vs `\n` line endings and trailing newline.
#[must_use]
pub fn splice_excerpt_into_document(
    full_source: &str,
    start_line_0: u32,
    end_line_0: u32,
    replacement_excerpt: &str,
) -> String {
    let (lines, eol, has_trailing_newline) = split_document_lines(full_source);
    let replacement_lines: Vec<&str> = replacement_excerpt
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();

    if lines.is_empty() {
        let mut out = replacement_lines.join(eol);
        if has_trailing_newline {
            out.push_str(eol);
        }
        return out;
    }

    let last_idx = lines.len().saturating_sub(1);
    let start_idx = (start_line_0 as usize).min(last_idx);
    let end_idx = (end_line_0 as usize).max(start_idx).min(last_idx);

    let mut merged = Vec::with_capacity(start_idx + replacement_lines.len() + (last_idx - end_idx));
    merged.extend_from_slice(&lines[..start_idx]);
    merged.extend_from_slice(&replacement_lines);
    merged.extend_from_slice(&lines[(end_idx + 1)..]);

    let mut out = merged.join(eol);
    if has_trailing_newline {
        out.push_str(eol);
    }
    out
}

/// Persists all dirty [`MultibufferExcerpt`]s back to disk.
///
/// Groups modified excerpts by [`MultibufferExcerpt::file_path`], rejects overlapping dirty ranges
/// within the same file, splices multiple excerpts in bottom-to-top (`start_line_0` descending)
/// order so earlier line indices never shift, writes each updated file, and returns the updated
/// `(PathBuf, new_full_content)` pairs so open editor tabs stay synchronized.
///
/// # Errors
///
/// Returns an error string if two dirty excerpts overlap within the same file, or if reading from
/// or writing to disk fails.
pub fn save_dirty_multibuffer_excerpts(
    excerpts: &[MultibufferExcerpt],
) -> Result<Vec<(PathBuf, String)>, String> {
    let mut grouped: BTreeMap<PathBuf, Vec<&MultibufferExcerpt>> = BTreeMap::new();
    for excerpt in excerpts.iter().filter(|e| e.is_dirty()) {
        grouped
            .entry(excerpt.file_path.clone())
            .or_default()
            .push(excerpt);
    }

    let mut updated_files = Vec::with_capacity(grouped.len());
    for (path, mut file_excerpts) in grouped {
        // Sort ascending first to detect overlapping edited ranges cleanly.
        file_excerpts.sort_by_key(|e| (e.start_line_0, e.end_line_0));
        for pair in file_excerpts.windows(2) {
            if pair[0].end_line_0 >= pair[1].start_line_0 {
                return Err(format!(
                    "Overlapping edited excerpts in {} (L{}-L{} overlaps L{}-L{})",
                    path.display(),
                    pair[0].start_line_0 + 1,
                    pair[0].end_line_0 + 1,
                    pair[1].start_line_0 + 1,
                    pair[1].end_line_0 + 1,
                ));
            }
        }

        // Apply bottom-to-top so line count changes in lower excerpts never shift upper ranges.
        file_excerpts.reverse();

        let mut content = std::fs::read_to_string(&path)
            .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
        for excerpt in file_excerpts {
            content = splice_excerpt_into_document(
                &content,
                excerpt.start_line_0,
                excerpt.end_line_0,
                &excerpt.edited_text,
            );
        }

        std::fs::write(&path, &content)
            .map_err(|err| format!("Failed to write {}: {err}", path.display()))?;
        updated_files.push((path, content));
    }

    Ok(updated_files)
}

/// Renders the centered `980 px × 620 px` Editable Multibuffer modal.
///
/// Displays source tabs (`Search Excerpts`, `Git Modified`, `Diagnostics & TODOs`), a live
/// modified-excerpt badge, **Save All Changes** and **Close (`Esc`)** actions, and a single
/// continuous scrollable stack of directly editable file-excerpt cards.
pub(crate) fn multibuffer_modal_view(
    state: Signal<MultibufferModalState>,
    on_action: impl Fn(MultibufferAction) + Copy + 'static,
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
        move |_| on_action(MultibufferAction::Close),
    );

    let modal_motion = modal_enter_motion(MotionMode::resolve(true, false, reduce_motion()));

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
                .accessibility_label("Dismiss Editable Multibuffer")
                .on_press(move || on_action(MultibufferAction::Close))
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0(),
        )
        .child(
            view()
                .bind_motion(&modal_motion)
                .test_id("multibuffer-modal")
                .w(px(980.0))
                .h(px(620.0))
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
                        .child(icon_view(Icon::Layers, 15.0))
                        .child(
                            text(move || {
                                state.with(|s| {
                                    if s.title.trim().is_empty() {
                                        "Editable Multibuffer".to_owned()
                                    } else {
                                        s.title.clone()
                                    }
                                })
                            })
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                        )
                        .child(when(
                            move || state.with(|s| !s.query.trim().is_empty()),
                            move || pill_badge(move || state.with(|s| s.query.clone())),
                        ))
                        .child(view().flex_1())
                        .child(pill_badge(move || {
                            state.with(|s| {
                                let dirty = s.dirty_count();
                                let total = s.excerpts.len();
                                if dirty == 0 {
                                    format!("{total} excerpts")
                                } else {
                                    format!("{dirty} modified | {total} excerpts")
                                }
                            })
                        }))
                        .child(action_button_disabled(
                            move || {
                                state.with(|s| {
                                    let dirty = s.dirty_count();
                                    if dirty > 0 {
                                        format!("Save All Changes ({dirty})")
                                    } else {
                                        "Save All Changes".to_owned()
                                    }
                                })
                            },
                            ButtonVariant::Primary,
                            move || state.with(|s| s.dirty_count() == 0),
                            move || on_action(MultibufferAction::SaveAllDirty),
                        ))
                        .child(close_action_button(
                            "Close",
                            "Close Editable Multibuffer (Esc)",
                            move || on_action(MultibufferAction::Close),
                        )),
                )
                // 2. Source Switcher Tabs
                .child(
                    view()
                        .px(px(14.0))
                        .py(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .children(
                            MultibufferSource::ALL
                                .into_iter()
                                .map(|src| source_tab_button(state, src, on_action)),
                        )
                        .child(view().flex_1())
                        .child(
                            text(
                                "Edit any excerpt inline and press Save All Changes to write back.",
                            )
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                // 3. Continuous Scrollable Stack of Editable Excerpt Cards
                .child(
                    scroll().smooth_wheel(true).flex_1().child(
                        view()
                            .flex_col()
                            .p_3()
                            .gap(px(10.0))
                            .child(when(
                                move || state.with(|s| s.excerpts.is_empty()),
                                move || {
                                    view().p_4().items_center().justify_center().child(
                                        text(move || {
                                            state.with(|s| match s.source {
                                                MultibufferSource::WorkspaceSearch => {
                                                    "No workspace search excerpts loaded yet."
                                                        .to_owned()
                                                }
                                                MultibufferSource::GitModified => {
                                                    "No modified Git hunks found in this workspace."
                                                        .to_owned()
                                                }
                                                MultibufferSource::DiagnosticsAndTodos => {
                                                    "No diagnostics or TODO excerpts reported."
                                                        .to_owned()
                                                }
                                            })
                                        })
                                        .text_xs()
                                        .text_color(move || theme().muted_foreground),
                                    )
                                },
                            ))
                            // Key stably by card identity & source line range (never `edited_text`)
                            // so typing inside a multiline excerpt editor keeps focus intact.
                            .child(each(
                                move || {
                                    state.with(|s| {
                                        s.excerpts
                                            .iter()
                                            .map(ExcerptCardMeta::from_excerpt)
                                            .collect::<Vec<_>>()
                                    })
                                },
                                |meta| {
                                    format!(
                                        "{}:{}:{}:{}",
                                        meta.id,
                                        meta.display_path,
                                        meta.start_line_0,
                                        meta.end_line_0
                                    )
                                },
                                move |meta_sig, _| {
                                    let meta = meta_sig.get_untracked();
                                    multibuffer_excerpt_card(state, meta, on_action)
                                },
                            )),
                    ),
                ),
        )
}

/// Stable structural metadata for an excerpt card (excluding volatile `edited_text`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExcerptCardMeta {
    id: usize,
    file_path: PathBuf,
    display_path: String,
    start_line_0: u32,
    end_line_0: u32,
    header_badge: String,
    initial_line_count: usize,
}

impl ExcerptCardMeta {
    fn from_excerpt(excerpt: &MultibufferExcerpt) -> Self {
        let initial_line_count = excerpt.original_text.lines().count().max(1);
        Self {
            id: excerpt.id,
            file_path: excerpt.file_path.clone(),
            display_path: excerpt.display_path.clone(),
            start_line_0: excerpt.start_line_0,
            end_line_0: excerpt.end_line_0,
            header_badge: excerpt.header_badge.clone(),
            initial_line_count,
        }
    }
}

/// Renders one source switcher tab pill in the multibuffer modal bar.
fn source_tab_button(
    state: Signal<MultibufferModalState>,
    source: MultibufferSource,
    on_action: impl Fn(MultibufferAction) + Copy + 'static,
) -> impl IntoElement {
    let is_active = move || state.with(|s| s.source == source);
    let hovered = signal(false);
    button()
        .accessibility_label(source.label())
        .selected(is_active)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(move || on_action(MultibufferAction::SwitchSource(source)))
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(px(6.0))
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
        )
}

/// Renders a single editable file-excerpt card inside [`multibuffer_modal_view`].
fn multibuffer_excerpt_card(
    state: Signal<MultibufferModalState>,
    meta: ExcerptCardMeta,
    on_action: impl Fn(MultibufferAction) + Copy + 'static,
) -> impl IntoElement {
    let id = meta.id;
    let open_path = meta.file_path.clone();
    let start_line_0 = meta.start_line_0;
    let range_label = format!("L{}–L{}", meta.start_line_0 + 1, meta.end_line_0 + 1);
    let display_path = meta.display_path;
    let editor_a11y = format!(
        "Edit excerpt {display_path} lines {} to {}",
        meta.start_line_0 + 1,
        meta.end_line_0 + 1
    );
    let badge = meta.header_badge;
    let has_badge = !badge.trim().is_empty();
    let min_editor_height = ((meta.initial_line_count as f32) * 19.0 + 16.0).clamp(64.0, 260.0);

    let is_dirty = move || {
        state.with(|s| {
            s.excerpts
                .iter()
                .find(|e| e.id == id)
                .is_some_and(MultibufferExcerpt::is_dirty)
        })
    };

    view()
        .rounded(px(8.0))
        .border_1()
        .border_color(move || {
            if is_dirty() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || theme().card)
        .flex_col()
        .overflow_hidden()
        // Excerpt Card Header Strip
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
                        text(display_path)
                            .text_xs()
                            .number_of_lines(1)
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().card_foreground),
                    ),
                )
                .child(pill_badge(range_label))
                .child(when(move || has_badge, move || pill_badge(badge.clone())))
                .child(when(is_dirty, move || {
                    view()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(move || theme().primary.opacity(0.16))
                        .child(
                            text("Modified")
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().primary),
                        )
                }))
                .child(when(is_dirty, move || {
                    action_button("Revert", ButtonVariant::Secondary, move || {
                        on_action(MultibufferAction::RevertExcerpt(id));
                    })
                }))
                .child(action_button(
                    "Open File",
                    ButtonVariant::Ghost,
                    move || {
                        on_action(MultibufferAction::JumpToFile {
                            path: open_path.clone(),
                            line_0: start_line_0,
                        });
                    },
                )),
        )
        // Editable Multiline Code Region
        .child(
            view()
                .p(px(6.0))
                .bg(move || theme().background)
                .focus_within(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    input()
                        .label(editor_a11y)
                        .multiline(true)
                        .auto_correct(false)
                        .value(move || {
                            state.with(|s| {
                                s.excerpts
                                    .iter()
                                    .find(|e| e.id == id)
                                    .map(|e| e.edited_text.clone())
                                    .unwrap_or_default()
                            })
                        })
                        .on_change(move |next: &str| {
                            on_action(MultibufferAction::UpdateExcerptText {
                                id,
                                text: next.to_owned(),
                            });
                        })
                        .placeholder("Edit excerpt...")
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .w_full()
                        .min_h(px(min_editor_height))
                        .p(px(6.0))
                        .text_xs()
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || theme().foreground),
                ),
        )
}

/// Splits `source` into logical lines while recording its dominant EOL (`"\r\n"` or `"\n"`) and
/// whether it ends with a trailing newline.
fn split_document_lines(source: &str) -> (Vec<&str>, &'static str, bool) {
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if source.is_empty() {
        return (Vec::new(), eol, false);
    }
    let has_trailing_newline = source.ends_with('\n');
    let body = source
        .strip_suffix("\r\n")
        .or_else(|| source.strip_suffix('\n'))
        .unwrap_or(source);
    let lines = body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    (lines, eol, has_trailing_newline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_excerpt_lines_clamps_bounds_and_normalizes_crlf() {
        let doc = "zero\r\none\r\ntwo\r\nthree\r\nfour\r\n";

        let (s0, e0, text0) = extract_excerpt_lines(doc, 0, 2);
        assert_eq!((s0, e0), (0, 2));
        assert_eq!(text0, "zero\none\ntwo");

        let (s1, e1, text1) = extract_excerpt_lines(doc, 2, 1);
        assert_eq!((s1, e1), (1, 3));
        assert_eq!(text1, "one\ntwo\nthree");

        let (s2, e2, text2) = extract_excerpt_lines(doc, 99, 1);
        assert_eq!((s2, e2), (3, 4));
        assert_eq!(text2, "three\nfour");

        assert_eq!(extract_excerpt_lines("", 0, 2), (0, 0, String::new()));
    }

    #[test]
    fn splice_excerpt_preserves_lf_crlf_and_trailing_newline() {
        // LF with trailing newline, growing line count from 1 line to 2 lines.
        let lf_doc = "alpha\nbeta\ngamma\n";
        let lf_out = splice_excerpt_into_document(lf_doc, 1, 1, "BETA_1\nBETA_2");
        assert_eq!(lf_out, "alpha\nBETA_1\nBETA_2\ngamma\n");

        // CRLF with trailing newline, shrinking 2 lines into 1 line.
        let crlf_doc = "a\r\nb\r\nc\r\nd\r\n";
        let crlf_out = splice_excerpt_into_document(crlf_doc, 1, 2, "BC");
        assert_eq!(crlf_out, "a\r\nBC\r\nd\r\n");

        // CRLF without trailing newline keeps no trailing newline.
        let crlf_no_trail = "first\r\nsecond\r\nthird";
        let crlf_no_trail_out = splice_excerpt_into_document(crlf_no_trail, 2, 2, "THIRD\nFOURTH");
        assert_eq!(crlf_no_trail_out, "first\r\nsecond\r\nTHIRD\r\nFOURTH");
    }

    #[test]
    fn save_dirty_multibuffer_excerpts_splices_multiple_excerpts_bottom_to_top_on_disk() {
        let unique = format!("ecclesia_multibuffer_test_{}", uuid::Uuid::now_v7());
        let temp_dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&temp_dir).expect("create temp test dir");

        let file_a = temp_dir.join("alpha.rs");
        let file_b = temp_dir.join("beta.txt");
        std::fs::write(&file_a, "l0\nl1\nl2\nl3\nl4\nl5\n").expect("write alpha.rs");
        std::fs::write(&file_b, "r0\r\nr1\r\nr2\r\n").expect("write beta.txt");

        let excerpts = vec![
            // Top excerpt in alpha.rs grows by 1 line (0..=1 -> 3 lines).
            MultibufferExcerpt {
                id: 1,
                file_path: file_a.clone(),
                display_path: "alpha.rs".to_owned(),
                start_line_0: 0,
                end_line_0: 1,
                header_badge: "match".to_owned(),
                original_text: "l0\nl1".to_owned(),
                edited_text: "L0\nL0_EXTRA\nL1".to_owned(),
            },
            // Bottom excerpt in alpha.rs shrinks from 2 lines to 1 line (4..=5 -> 1 line).
            MultibufferExcerpt {
                id: 2,
                file_path: file_a.clone(),
                display_path: "alpha.rs".to_owned(),
                start_line_0: 4,
                end_line_0: 5,
                header_badge: "match".to_owned(),
                original_text: "l4\nl5".to_owned(),
                edited_text: "L4_5_MERGED".to_owned(),
            },
            // Clean excerpt in beta.txt (should not trigger a write if untouched).
            MultibufferExcerpt {
                id: 3,
                file_path: file_b.clone(),
                display_path: "beta.txt".to_owned(),
                start_line_0: 0,
                end_line_0: 0,
                header_badge: "clean".to_owned(),
                original_text: "r0".to_owned(),
                edited_text: "r0".to_owned(),
            },
            // Dirty excerpt in beta.txt preserving CRLF.
            MultibufferExcerpt {
                id: 4,
                file_path: file_b.clone(),
                display_path: "beta.txt".to_owned(),
                start_line_0: 1,
                end_line_0: 2,
                header_badge: "diff".to_owned(),
                original_text: "r1\nr2".to_owned(),
                edited_text: "R1_NEW\nR2_NEW".to_owned(),
            },
        ];

        let saved = save_dirty_multibuffer_excerpts(&excerpts).expect("save dirty excerpts");
        assert_eq!(saved.len(), 2);

        let disk_a = std::fs::read_to_string(&file_a).expect("read alpha.rs");
        let disk_b = std::fs::read_to_string(&file_b).expect("read beta.txt");

        assert_eq!(disk_a, "L0\nL0_EXTRA\nL1\nl2\nl3\nL4_5_MERGED\n");
        assert_eq!(disk_b, "r0\r\nR1_NEW\r\nR2_NEW\r\n");

        // Returned contents match disk contents for immediate editor-tab synchronization.
        assert!(saved.iter().any(|(p, c)| p == &file_a && c == &disk_a));
        assert!(saved.iter().any(|(p, c)| p == &file_b && c == &disk_b));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn save_dirty_multibuffer_excerpts_rejects_overlapping_dirty_ranges() {
        let path = PathBuf::from("nonexistent_overlap_check.rs");
        let excerpts = vec![
            MultibufferExcerpt {
                id: 1,
                file_path: path.clone(),
                display_path: "a.rs".to_owned(),
                start_line_0: 0,
                end_line_0: 3,
                header_badge: String::new(),
                original_text: "a".to_owned(),
                edited_text: "a_mod".to_owned(),
            },
            MultibufferExcerpt {
                id: 2,
                file_path: path,
                display_path: "a.rs".to_owned(),
                start_line_0: 3,
                end_line_0: 5,
                header_badge: String::new(),
                original_text: "b".to_owned(),
                edited_text: "b_mod".to_owned(),
            },
        ];

        let err = save_dirty_multibuffer_excerpts(&excerpts)
            .expect_err("overlapping dirty ranges must be rejected");
        assert!(err.contains("Overlapping edited excerpts"));
    }
}
