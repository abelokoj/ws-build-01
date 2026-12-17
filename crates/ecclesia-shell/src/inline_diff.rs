//! Inline expandable Git diff hunks engine and peek card UI (Zed & VS Code parity).
//!
//! Provides a zero-dependency pure-Rust Myers line-diff engine with common prefix/suffix
//! trimming and an O(N) large-file fallback, hunk lookup at cursor, exact in-buffer hunk
//! revert preserving trailing newlines and line endings, `git apply --cached --unidiff-zero`
//! patch synthesis, and the docked inline diff peek strip rendered above the editor.

#![forbid(unsafe_code)]

use std::fmt::Write as _;

use ecclesia_ui::controls::{
    ButtonVariant, action_button_with_tooltip, bar_tooltip, close_action_button, pill_badge,
};
use ecclesia_ui::icons::{Icon, icon_view};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::AdaptiveColor;
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;

/// Maximum combined trimmed middle-slice line count for running full Myers diff before
/// switching to the linear large-file fallback.
const MAX_MYERS_LINES: usize = 4_000;

/// Maximum edit distance explored by Myers diff before falling back to a single-hunk summary.
const MAX_MYERS_EDIT_DISTANCE: usize = 512;

/// Classification of a contiguous line-level diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetailedHunkKind {
    /// Pure insertion of one or more lines with no deleted lines.
    Added,
    /// Replacement of one or more original lines with one or more new lines.
    Modified,
    /// Pure deletion of one or more lines with no inserted lines.
    Deleted,
}

impl DetailedHunkKind {
    /// Human-readable display label for badges and accessibility labels.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Modified => "Modified",
            Self::Deleted => "Deleted",
        }
    }
}

/// Detailed line-level diff hunk including both original and modified line payloads.
///
/// Coordinates follow standard unified-diff `-U0` conventions so patches can be fed directly
/// into `git apply --cached --unidiff-zero`:
/// - When `old_count > 0`, `old_start_1based` is the 1-based first original line (`>= 1`).
/// - When `old_count == 0` (pure insertion), `old_start_1based` is the 1-based anchor line
///   immediately preceding the insertion (`0` when inserted before line 1).
/// - When `new_count > 0`, `new_start_1based` is the 1-based first current line (`>= 1`).
/// - When `new_count == 0` (pure deletion), `new_start_1based` is the 1-based anchor line
///   immediately preceding the deletion (`0` when deleted from the top of the file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailedDiffHunk {
    /// Zero-based sequential index of this hunk within the document's diff hunk list.
    pub index: usize,
    /// Classification of this hunk (`Added`, `Modified`, or `Deleted`).
    pub kind: DetailedHunkKind,
    /// 1-based start line (or `-U0` anchor line when `old_count == 0`) in the base text.
    pub old_start_1based: u32,
    /// Number of base lines spanned by this hunk.
    pub old_count: u32,
    /// 1-based start line (or `-U0` anchor line when `new_count == 0`) in the current text.
    pub new_start_1based: u32,
    /// Number of current lines spanned by this hunk.
    pub new_count: u32,
    /// Original lines removed or replaced by this hunk (without trailing line terminators).
    pub old_lines: Vec<String>,
    /// Current lines inserted or replacing the original lines (without trailing line terminators).
    pub new_lines: Vec<String>,
}

impl DetailedDiffHunk {
    /// Returns the 0-based start line index in the base text.
    #[must_use]
    pub(crate) fn old_start_0based(&self) -> usize {
        if self.old_count == 0 {
            usize::try_from(self.old_start_1based).unwrap_or(0)
        } else {
            usize::try_from(self.old_start_1based.saturating_sub(1)).unwrap_or(0)
        }
    }

    /// Returns the 0-based start line index in the current text.
    #[must_use]
    pub(crate) fn new_start_0based(&self) -> usize {
        if self.new_count == 0 {
            usize::try_from(self.new_start_1based).unwrap_or(0)
        } else {
            usize::try_from(self.new_start_1based.saturating_sub(1)).unwrap_or(0)
        }
    }

    /// Formats a concise line-range badge such as `L12–L16`, `L12`, `After L12`, or `Top`.
    #[must_use]
    pub fn line_range_label(&self) -> String {
        if self.new_count == 0 {
            if self.new_start_1based == 0 {
                "Top".to_owned()
            } else {
                format!("After L{}", self.new_start_1based)
            }
        } else if self.new_count == 1 {
            format!("L{}", self.new_start_1based)
        } else {
            let end = self
                .new_start_1based
                .saturating_add(self.new_count.saturating_sub(1));
            format!("L{}–L{end}", self.new_start_1based)
        }
    }
}

/// Reactive state backing [`inline_diff_peek_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InlineDiffPeekState {
    /// Whether the inline diff peek strip is currently open above the editor.
    pub open: bool,
    /// Index of the currently inspected hunk inside [`Self::hunks`].
    pub active_hunk_idx: usize,
    /// All computed diff hunks for the active buffer against its baseline.
    pub hunks: Vec<DetailedDiffHunk>,
    /// Short display label of the inspected file (e.g. `"main.rs"`).
    pub file_label: String,
    /// Whether the active file has a Git `HEAD` baseline and supports staging individual hunks.
    pub has_git_head: bool,
}

impl InlineDiffPeekState {
    /// Returns the active hunk clamped to the valid range of [`Self::hunks`], if any exist.
    #[must_use]
    pub fn active_hunk(&self) -> Option<(usize, &DetailedDiffHunk)> {
        if self.hunks.is_empty() {
            return None;
        }
        let idx = self.active_hunk_idx.min(self.hunks.len() - 1);
        self.hunks.get(idx).map(|h| (idx, h))
    }
}

/// User actions emitted by [`inline_diff_peek_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InlineDiffAction {
    /// Navigate to the previous diff hunk (wrapping around).
    PrevHunk,
    /// Navigate to the next diff hunk (wrapping around).
    NextHunk,
    /// Stage the specified hunk index into the Git index via `git apply --cached --unidiff-zero`.
    StageHunk(usize),
    /// Revert the specified hunk index inside the active editor buffer.
    RevertHunk(usize),
    /// Copy the original (`old_lines`) text of the specified hunk index to the clipboard.
    CopyOriginal(usize),
    /// Promote the current inspection into the full interactive side-by-side Split Diff modal.
    OpenSplitDiff,
    /// Dismiss the inline diff peek strip.
    Close,
}

/// Internal edit operation emitted by the pure-Rust Myers diff engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// Splits text into logical lines without `\r` or `\n` terminators.
#[must_use]
pub(crate) fn split_lines_logical(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.lines().map(str::to_owned).collect()
    }
}

/// Computes all contiguous line-level diff hunks transforming `base_text` into `current_text`.
///
/// Uses prefix/suffix trimming followed by Eugene Myers' O((N+M)D) shortest-edit-script
/// algorithm, with a guaranteed-linear fallback when the changed interior exceeds
/// 4,000 lines or the edit-distance budget.
#[must_use]
pub fn compute_detailed_diff_hunks(base_text: &str, current_text: &str) -> Vec<DetailedDiffHunk> {
    if base_text == current_text {
        return Vec::new();
    }

    let base_lines = split_lines_logical(base_text);
    let current_lines = split_lines_logical(current_text);

    if base_lines == current_lines {
        return Vec::new();
    }

    // 1. Trim identical prefix and suffix in O(min(N, M)) so small edits in huge files stay tiny.
    let mut prefix = 0usize;
    let min_len = base_lines.len().min(current_lines.len());
    while prefix < min_len && base_lines[prefix] == current_lines[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < (base_lines.len() - prefix)
        && suffix < (current_lines.len() - prefix)
        && base_lines[base_lines.len() - 1 - suffix]
            == current_lines[current_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid_end = base_lines.len() - suffix;
    let new_mid_end = current_lines.len() - suffix;
    let old_mid: Vec<&str> = base_lines[prefix..old_mid_end]
        .iter()
        .map(String::as_str)
        .collect();
    let new_mid: Vec<&str> = current_lines[prefix..new_mid_end]
        .iter()
        .map(String::as_str)
        .collect();

    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }

    if old_mid.is_empty() || new_mid.is_empty() {
        return vec![make_hunk(
            0,
            prefix,
            old_mid_end,
            prefix,
            new_mid_end,
            &base_lines,
            &current_lines,
        )];
    }

    // 2. Run Myers on the trimmed interior if within bounds, otherwise safe O(N) single-hunk fallback.
    if old_mid.len().saturating_add(new_mid.len()) <= MAX_MYERS_LINES
        && let Some(ops) = myers_diff_ops(&old_mid, &new_mid, MAX_MYERS_EDIT_DISTANCE)
    {
        return group_ops_into_hunks(&ops, prefix, &base_lines, &current_lines);
    }

    vec![make_hunk(
        0,
        prefix,
        old_mid_end,
        prefix,
        new_mid_end,
        &base_lines,
        &current_lines,
    )]
}

/// Runs Myers' O((N+M)D) forward search and backtracks the shortest edit script for `a` -> `b`.
///
/// Returns `None` if the shortest edit distance exceeds `max_d`.
fn myers_diff_ops(a: &[&str], b: &[&str], max_d: usize) -> Option<Vec<EditOp>> {
    let n = a.len();
    let m = b.len();
    let limit = max_d.min(n.saturating_add(m));
    let offset = limit;
    let mut v = vec![0usize; 2 * limit + 1];
    let mut trace: Vec<Vec<usize>> = Vec::new();
    let mut found_d: Option<usize> = None;

    'outer: for d in 0..=limit {
        let d_i = isize::try_from(d).ok()?;
        let mut k = -d_i;
        while k <= d_i {
            let mut x = if d == 0 {
                0
            } else if k == -d_i
                || (k != d_i && {
                    let left_idx = usize::try_from(k - 1 + isize::try_from(offset).ok()?).ok()?;
                    let right_idx = usize::try_from(k + 1 + isize::try_from(offset).ok()?).ok()?;
                    v[left_idx] < v[right_idx]
                })
            {
                let right_idx = usize::try_from(k + 1 + isize::try_from(offset).ok()?).ok()?;
                v[right_idx]
            } else {
                let left_idx = usize::try_from(k - 1 + isize::try_from(offset).ok()?).ok()?;
                v[left_idx].saturating_add(1)
            };

            let mut y = usize::try_from(isize::try_from(x).ok()? - k).unwrap_or(0);
            while x < n && y < m && a[x] == b[y] {
                x += 1;
                y += 1;
            }

            let cur_idx = usize::try_from(k + isize::try_from(offset).ok()?).ok()?;
            v[cur_idx] = x;

            if x == n && y == m {
                found_d = Some(d);
                break 'outer;
            }
            k += 2;
        }
        trace.push(v[offset - d..=offset + d].to_vec());
    }

    let d_final = found_d?;
    let mut ops = Vec::with_capacity(n.saturating_add(m));
    let mut x = n;
    let mut y = m;

    for d in (1..=d_final).rev() {
        let prev_v = trace.get(d - 1)?;
        let prev_d_i = isize::try_from(d - 1).ok()?;
        let d_i = isize::try_from(d).ok()?;
        let k = isize::try_from(x).ok()? - isize::try_from(y).ok()?;

        let get_prev = |diag: isize| -> Option<usize> {
            let idx = usize::try_from(diag + prev_d_i).ok()?;
            prev_v.get(idx).copied()
        };

        let prev_k = if k == -d_i || (k != d_i && get_prev(k - 1)? < get_prev(k + 1)?) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = get_prev(prev_k)?;
        let prev_y = usize::try_from(isize::try_from(prev_x).ok()? - prev_k).unwrap_or(0);

        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            ops.push(EditOp::Equal(x, y));
        }

        if x == prev_x {
            y = y.saturating_sub(1);
            ops.push(EditOp::Insert(y));
        } else {
            x = x.saturating_sub(1);
            ops.push(EditOp::Delete(x));
        }
    }

    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        ops.push(EditOp::Equal(x, y));
    }

    ops.reverse();
    Some(ops)
}

/// Groups contiguous non-equal [`EditOp`] sequences into [`DetailedDiffHunk`] items.
fn group_ops_into_hunks(
    ops: &[EditOp],
    prefix: usize,
    base_lines: &[String],
    current_lines: &[String],
) -> Vec<DetailedDiffHunk> {
    let mut hunks = Vec::new();
    let mut old_cursor = prefix;
    let mut new_cursor = prefix;

    let mut in_hunk = false;
    let mut hunk_old_start = prefix;
    let mut hunk_new_start = prefix;

    for &op in ops {
        match op {
            EditOp::Equal(_, _) => {
                if in_hunk {
                    hunks.push(make_hunk(
                        hunks.len(),
                        hunk_old_start,
                        old_cursor,
                        hunk_new_start,
                        new_cursor,
                        base_lines,
                        current_lines,
                    ));
                    in_hunk = false;
                }
                old_cursor += 1;
                new_cursor += 1;
            }
            EditOp::Delete(_) => {
                if !in_hunk {
                    hunk_old_start = old_cursor;
                    hunk_new_start = new_cursor;
                    in_hunk = true;
                }
                old_cursor += 1;
            }
            EditOp::Insert(_) => {
                if !in_hunk {
                    hunk_old_start = old_cursor;
                    hunk_new_start = new_cursor;
                    in_hunk = true;
                }
                new_cursor += 1;
            }
        }
    }

    if in_hunk {
        hunks.push(make_hunk(
            hunks.len(),
            hunk_old_start,
            old_cursor,
            hunk_new_start,
            new_cursor,
            base_lines,
            current_lines,
        ));
    }

    hunks
}

/// Builds a [`DetailedDiffHunk`] from 0-based half-open line slices in `base_lines` and `current_lines`.
fn make_hunk(
    index: usize,
    old_start_0: usize,
    old_end_0: usize,
    new_start_0: usize,
    new_end_0: usize,
    base_lines: &[String],
    current_lines: &[String],
) -> DetailedDiffHunk {
    let old_count_usize = old_end_0.saturating_sub(old_start_0);
    let new_count_usize = new_end_0.saturating_sub(new_start_0);

    let kind = if old_count_usize == 0 {
        DetailedHunkKind::Added
    } else if new_count_usize == 0 {
        DetailedHunkKind::Deleted
    } else {
        DetailedHunkKind::Modified
    };

    let old_start_1based = if old_count_usize == 0 {
        u32::try_from(old_start_0).unwrap_or(u32::MAX)
    } else {
        u32::try_from(old_start_0.saturating_add(1)).unwrap_or(u32::MAX)
    };
    let new_start_1based = if new_count_usize == 0 {
        u32::try_from(new_start_0).unwrap_or(u32::MAX)
    } else {
        u32::try_from(new_start_0.saturating_add(1)).unwrap_or(u32::MAX)
    };

    DetailedDiffHunk {
        index,
        kind,
        old_start_1based,
        old_count: u32::try_from(old_count_usize).unwrap_or(u32::MAX),
        new_start_1based,
        new_count: u32::try_from(new_count_usize).unwrap_or(u32::MAX),
        old_lines: base_lines[old_start_0..old_end_0].to_vec(),
        new_lines: current_lines[new_start_0..new_end_0].to_vec(),
    }
}

/// Returns the index of the hunk containing or immediately adjacent to `line_0based`,
/// or the nearest hunk by line distance if none directly contains `line_0based`.
///
/// Returns `None` only when `hunks` is empty.
#[must_use]
pub fn find_hunk_at_line(hunks: &[DetailedDiffHunk], line_0based: u32) -> Option<usize> {
    if hunks.is_empty() {
        return None;
    }

    // 1. Direct containment (or exact deletion anchor match).
    for (idx, hunk) in hunks.iter().enumerate() {
        if hunk.new_count > 0 {
            let start = hunk.new_start_1based.saturating_sub(1);
            let end = start.saturating_add(hunk.new_count);
            if line_0based >= start && line_0based < end {
                return Some(idx);
            }
        } else if line_0based == hunk.new_start_1based {
            return Some(idx);
        }
    }

    // 2. Immediately adjacent to a pure deletion marker (line directly above the deletion).
    for (idx, hunk) in hunks.iter().enumerate() {
        if hunk.new_count == 0
            && hunk.new_start_1based > 0
            && line_0based == hunk.new_start_1based - 1
        {
            return Some(idx);
        }
    }

    // 3. Nearest hunk by vertical line distance.
    hunks
        .iter()
        .enumerate()
        .min_by_key(|(_, hunk)| hunk_distance_to_line(hunk, line_0based))
        .map(|(idx, _)| idx)
}

/// Computes the vertical line distance between `hunk` and `line_0based`.
fn hunk_distance_to_line(hunk: &DetailedDiffHunk, line_0based: u32) -> u32 {
    if hunk.new_count > 0 {
        let start = hunk.new_start_1based.saturating_sub(1);
        let end_inclusive = start.saturating_add(hunk.new_count.saturating_sub(1));
        if line_0based < start {
            start - line_0based
        } else {
            line_0based.saturating_sub(end_inclusive)
        }
    } else {
        let anchor = hunk.new_start_1based;
        anchor.abs_diff(line_0based)
    }
}

/// Reverts a single [`DetailedDiffHunk`] inside `current_text` by replacing its new line range
/// back with `hunk.old_lines`, preserving the buffer's line ending style (`\n` vs `\r\n`) and
/// trailing newline.
#[must_use]
pub fn revert_hunk_in_text(current_text: &str, hunk: &DetailedDiffHunk) -> String {
    let eol = if current_text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let had_trailing_newline = current_text.ends_with('\n');
    let mut lines = split_lines_logical(current_text);

    if hunk.new_count == 0 {
        let insert_at = usize::try_from(hunk.new_start_1based)
            .unwrap_or(lines.len())
            .min(lines.len());
        lines.splice(insert_at..insert_at, hunk.old_lines.iter().cloned());
    } else {
        let start = usize::try_from(hunk.new_start_1based.saturating_sub(1))
            .unwrap_or(lines.len())
            .min(lines.len());
        let count = usize::try_from(hunk.new_count).unwrap_or(0);
        let end = start.saturating_add(count).min(lines.len());
        lines.splice(start..end, hunk.old_lines.iter().cloned());
    }

    if lines.is_empty() {
        return String::new();
    }

    let mut out = lines.join(eol);
    if had_trailing_newline {
        out.push_str(eol);
    }
    out
}

/// Builds a minimal unified diff patch for `hunk` ready to be piped into
/// `git apply --cached --unidiff-zero`.
///
/// Format:
/// ```text
/// --- a/{rel_path}
/// +++ b/{rel_path}
/// @@ -{old_start},{old_count} +{new_start},{new_count} @@
/// -old line
/// +new line
/// ```
#[must_use]
pub fn build_unified_patch_for_hunk(rel_path: &str, hunk: &DetailedDiffHunk) -> String {
    if hunk.old_lines.is_empty() && hunk.new_lines.is_empty() {
        return String::new();
    }

    let normalized = rel_path
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_owned();
    let path = if normalized.is_empty() {
        "file".to_owned()
    } else {
        normalized
    };

    let mut out = String::new();
    let _ = writeln!(out, "--- a/{path}");
    let _ = writeln!(out, "+++ b/{path}");
    let _ = writeln!(
        out,
        "@@ -{},{} +{},{} @@",
        hunk.old_start_1based, hunk.old_count, hunk.new_start_1based, hunk.new_count
    );

    for line in &hunk.old_lines {
        let _ = writeln!(out, "-{line}");
    }
    for line in &hunk.new_lines {
        let _ = writeln!(out, "+{line}");
    }

    out
}

/// Semantic diff addition accent resolved from the active NSH theme (`success` fallback green).
#[must_use]
pub(crate) fn diff_added_color() -> AdaptiveColor {
    theme()
        .color("success")
        .unwrap_or_else(|| hsla(0.39, 0.65, 0.42, 1.0).into())
}

/// Semantic diff modification accent resolved from the active NSH theme (`warning` fallback amber).
#[must_use]
pub(crate) fn diff_modified_color() -> AdaptiveColor {
    theme()
        .color("warning")
        .unwrap_or_else(|| hsla(0.10, 0.85, 0.48, 1.0).into())
}

/// Semantic diff deletion accent resolved from the active NSH theme (`destructive`).
#[must_use]
pub(crate) fn diff_deleted_color() -> AdaptiveColor {
    theme().destructive
}

/// Semantic accent color for a [`DetailedHunkKind`].
#[must_use]
fn hunk_kind_color(kind: DetailedHunkKind) -> AdaptiveColor {
    match kind {
        DetailedHunkKind::Added => diff_added_color(),
        DetailedHunkKind::Modified => diff_modified_color(),
        DetailedHunkKind::Deleted => diff_deleted_color(),
    }
}

/// Renders the docked inline diff hunk peek strip positioned directly above the editor.
///
/// Displays the active hunk counter (`Hunk k / N`), kind badge (`Added`/`Modified`/`Deleted`),
/// line range (`L12–L16`), **Prev** / **Next** navigation buttons, **Stage Hunk** (when
/// `has_git_head`), **Revert Hunk**, **Copy Original**, **Split Diff**, and **Close (`Esc`)**,
/// followed by a compact scrollable diff preview with semantic red/green line tints.
pub(crate) fn inline_diff_peek_view(
    state: Signal<InlineDiffPeekState>,
    on_action: impl Fn(InlineDiffAction) + Copy + 'static,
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
        move |_| on_action(InlineDiffAction::Close),
    );

    view()
        .test_id("inline-diff-peek")
        .w_full()
        .flex_col()
        .bg(move || theme().card)
        .border_b_1()
        .border_color(move || theme().border)
        // 1. Compact Header & Hunk Action Strip
        .child(
            view()
                .px(px(10.0))
                .py(px(6.0))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(icon_view(Icon::GitBranch, 13.0))
                .child(
                    text(move || {
                        state.with(|s| {
                            if s.file_label.trim().is_empty() {
                                "Inline Diff".to_owned()
                            } else {
                                s.file_label.clone()
                            }
                        })
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
                )
                .child(pill_badge(move || {
                    state.with(|s| match s.active_hunk() {
                        Some((idx, _)) => format!("Hunk {} / {}", idx + 1, s.hunks.len()),
                        None => "No changes".to_owned(),
                    })
                }))
                .child(when(
                    move || state.with(|s| !s.hunks.is_empty()),
                    move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                view()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(move || {
                                        state.with(|s| {
                                            s.active_hunk()
                                                .map(|(_, h)| hunk_kind_color(h.kind))
                                                .unwrap_or_else(|| theme().border)
                                        })
                                    })
                                    .bg(move || {
                                        state.with(|s| {
                                            s.active_hunk()
                                                .map(|(_, h)| hunk_kind_color(h.kind).opacity(0.14))
                                                .unwrap_or_else(|| theme().muted)
                                        })
                                    })
                                    .child(
                                        text(move || {
                                            state.with(|s| {
                                                s.active_hunk()
                                                    .map(|(_, h)| h.kind.label())
                                                    .unwrap_or("")
                                            })
                                        })
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(
                                            move || {
                                                state.with(|s| {
                                                    s.active_hunk()
                                                        .map(|(_, h)| hunk_kind_color(h.kind))
                                                        .unwrap_or_else(|| theme().muted_foreground)
                                                })
                                            },
                                        ),
                                    ),
                            )
                            .child(pill_badge(move || {
                                state.with(|s| {
                                    s.active_hunk()
                                        .map(|(_, h)| h.line_range_label())
                                        .unwrap_or_default()
                                })
                            }))
                    },
                ))
                .child(view().flex_1())
                .child(compact_peek_button(
                    "Prev",
                    "Previous Diff Hunk",
                    move || on_action(InlineDiffAction::PrevHunk),
                ))
                .child(compact_peek_button("Next", "Next Diff Hunk", move || {
                    on_action(InlineDiffAction::NextHunk)
                }))
                .child(when(
                    move || state.with(|s| s.has_git_head && !s.hunks.is_empty()),
                    move || {
                        action_button_with_tooltip(
                            "Stage Hunk",
                            "Stage this diff hunk into the Git index",
                            ButtonVariant::Primary,
                            move || {
                                if let Some(idx) =
                                    state.with_untracked(|s| s.active_hunk().map(|(i, _)| i))
                                {
                                    on_action(InlineDiffAction::StageHunk(idx));
                                }
                            },
                        )
                    },
                ))
                .child(when(
                    move || state.with(|s| !s.hunks.is_empty()),
                    move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .child(action_button_with_tooltip(
                                "Revert Hunk",
                                "Revert this hunk back to the baseline text",
                                ButtonVariant::Secondary,
                                move || {
                                    if let Some(idx) =
                                        state.with_untracked(|s| s.active_hunk().map(|(i, _)| i))
                                    {
                                        on_action(InlineDiffAction::RevertHunk(idx));
                                    }
                                },
                            ))
                            .child(compact_peek_button(
                                "Copy Original",
                                "Copy the original removed lines to the clipboard",
                                move || {
                                    if let Some(idx) =
                                        state.with_untracked(|s| s.active_hunk().map(|(i, _)| i))
                                    {
                                        on_action(InlineDiffAction::CopyOriginal(idx));
                                    }
                                },
                            ))
                    },
                ))
                .child(compact_peek_button(
                    "Split Diff",
                    "Open side-by-side Split Diff view",
                    move || on_action(InlineDiffAction::OpenSplitDiff),
                ))
                .child(close_action_button(
                    "Close",
                    "Close Inline Diff Peek (Esc)",
                    move || on_action(InlineDiffAction::Close),
                )),
        )
        // 2. Compact Scrollable Hunk Preview (`- deleted` and `+ added` lines)
        .child(
            scroll().smooth_wheel(true).h(px(156.0)).w_full().child(
                view()
                    .flex_col()
                    .p(px(8.0))
                    .gap(px(2.0))
                    .child(when(
                        move || state.with(|s| s.hunks.is_empty()),
                        move || {
                            view().px(px(6.0)).py(px(8.0)).child(
                                text("No uncommitted differences in this buffer.")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                        },
                    ))
                    .child(each(
                        move || state.with(collect_active_hunk_preview_lines),
                        |line| {
                            format!(
                                "{}:{}:{}:{}",
                                line.seq,
                                u8::from(line.is_added),
                                line.line_number,
                                line.content
                            )
                        },
                        move |row_sig, _| {
                            let line = row_sig.get_untracked();
                            inline_diff_preview_row(line)
                        },
                    )),
            ),
        )
}

/// Single rendered line inside the inline diff hunk peek preview.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewDiffLine {
    seq: usize,
    is_added: bool,
    line_number: u32,
    content: String,
}

/// Collects the ordered `- deleted` followed by `+ added` lines for the currently active hunk.
fn collect_active_hunk_preview_lines(state: &InlineDiffPeekState) -> Vec<PreviewDiffLine> {
    let Some((_, hunk)) = state.active_hunk() else {
        return Vec::new();
    };
    let mut rows = Vec::with_capacity(hunk.old_lines.len() + hunk.new_lines.len());
    let mut seq = 0usize;

    for (offset, text_line) in hunk.old_lines.iter().enumerate() {
        let line_no = hunk
            .old_start_1based
            .saturating_add(u32::try_from(offset).unwrap_or(0));
        rows.push(PreviewDiffLine {
            seq,
            is_added: false,
            line_number: line_no,
            content: text_line.clone(),
        });
        seq += 1;
    }

    for (offset, text_line) in hunk.new_lines.iter().enumerate() {
        let line_no = hunk
            .new_start_1based
            .saturating_add(u32::try_from(offset).unwrap_or(0));
        rows.push(PreviewDiffLine {
            seq,
            is_added: true,
            line_number: line_no,
            content: text_line.clone(),
        });
        seq += 1;
    }

    rows
}

/// Renders one `- deleted` (soft red) or `+ added` (soft green) line row inside the peek card.
fn inline_diff_preview_row(line: PreviewDiffLine) -> impl IntoElement {
    let is_added = line.is_added;
    let marker = if is_added { "+" } else { "-" };
    let gutter = format!("{marker} {:>4}", line.line_number);
    let display_text = if line.content.is_empty() {
        " ".to_owned()
    } else {
        line.content
    };

    view()
        .w_full()
        .px(px(8.0))
        .py(px(2.5))
        .rounded(px(4.0))
        .border_l_1()
        .border_color(move || {
            if is_added {
                diff_added_color()
            } else {
                diff_deleted_color()
            }
        })
        .bg(move || {
            if is_added {
                diff_added_color().opacity(0.12)
            } else {
                diff_deleted_color().opacity(0.12)
            }
        })
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            view().w(px(48.0)).flex_shrink(0.0).child(
                text(gutter)
                    .text_size(px(11.0))
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || {
                        if is_added {
                            diff_added_color()
                        } else {
                            diff_deleted_color()
                        }
                    }),
            ),
        )
        .child(
            view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                text(display_text)
                    .text_xs()
                    .font_family(DEFAULT_CODE_FONT_STACK)
                    .text_color(move || theme().foreground),
            ),
        )
}

/// Compact secondary pill button used for inline peek navigation and utility actions.
fn compact_peek_button(
    label: &'static str,
    tooltip_text: &'static str,
    on_press: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(tooltip_text)
        .tooltip(bar_tooltip(tooltip_text))
        .on_press(on_press)
        .cursor(Cursor::Pointer)
        .h(px(26.0))
        .px(px(8.0))
        .rounded(move || theme().radius * 0.7)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.85))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .items_center()
        .justify_center()
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().secondary_foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_texts_produce_no_hunks() {
        let text = "alpha\nbeta\ngamma\n";
        assert!(compute_detailed_diff_hunks(text, text).is_empty());
        assert!(compute_detailed_diff_hunks("", "").is_empty());
    }

    #[test]
    fn compute_hunks_handles_added_modified_and_deleted() {
        let base = "line1\nline2\nline3\nline4\nline5\n";
        let current = "line1\nLINE2\nline3\ninserted\nline5\n";
        let hunks = compute_detailed_diff_hunks(base, current);

        assert_eq!(hunks.len(), 2);

        assert_eq!(hunks[0].index, 0);
        assert_eq!(hunks[0].kind, DetailedHunkKind::Modified);
        assert_eq!(hunks[0].old_start_1based, 2);
        assert_eq!(hunks[0].old_count, 1);
        assert_eq!(hunks[0].new_start_1based, 2);
        assert_eq!(hunks[0].new_count, 1);
        assert_eq!(hunks[0].old_lines, vec!["line2"]);
        assert_eq!(hunks[0].new_lines, vec!["LINE2"]);

        assert_eq!(hunks[1].index, 1);
        assert_eq!(hunks[1].kind, DetailedHunkKind::Modified);
        assert_eq!(hunks[1].old_start_1based, 4);
        assert_eq!(hunks[1].old_count, 1);
        assert_eq!(hunks[1].new_start_1based, 4);
        assert_eq!(hunks[1].new_count, 1);
        assert_eq!(hunks[1].old_lines, vec!["line4"]);
        assert_eq!(hunks[1].new_lines, vec!["inserted"]);
    }

    #[test]
    fn revert_hunk_round_trips_back_to_base_for_all_kinds() {
        // Pure addition (at top and in middle)
        let base_add = "a\nb\nc\n";
        let cur_add = "top\na\nb\nmid1\nmid2\nc\n";
        let hunks = compute_detailed_diff_hunks(base_add, cur_add);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].kind, DetailedHunkKind::Added);
        assert_eq!(hunks[1].kind, DetailedHunkKind::Added);
        // Revert bottom-to-top to keep earlier coordinates valid.
        let step1 = revert_hunk_in_text(cur_add, &hunks[1]);
        let restored = revert_hunk_in_text(&step1, &hunks[0]);
        assert_eq!(restored, base_add);

        // Pure deletion (top, middle, bottom)
        let base_del = "first\nsecond\nthird\nfourth\nfifth\n";
        let cur_del = "second\nfourth\n";
        let del_hunks = compute_detailed_diff_hunks(base_del, cur_del);
        assert_eq!(del_hunks.len(), 3);
        assert!(
            del_hunks
                .iter()
                .all(|h| h.kind == DetailedHunkKind::Deleted)
        );
        let mut text = cur_del.to_owned();
        for hunk in del_hunks.iter().rev() {
            text = revert_hunk_in_text(&text, hunk);
        }
        assert_eq!(text, base_del);

        // Unbalanced modification without trailing newline
        let base_mod = "alpha\nbeta\ngamma\ndelta";
        let cur_mod = "alpha\nBETA1\nBETA2\nBETA3\ndelta";
        let mod_hunks = compute_detailed_diff_hunks(base_mod, cur_mod);
        assert_eq!(mod_hunks.len(), 1);
        assert_eq!(mod_hunks[0].kind, DetailedHunkKind::Modified);
        assert_eq!(revert_hunk_in_text(cur_mod, &mod_hunks[0]), base_mod);
    }

    #[test]
    fn find_hunk_at_line_selects_containing_adjacent_or_nearest() {
        let base = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let current = "1\nTWO\nTHREE\n4\n5\n6\n7\n9\n10\n";
        let hunks = compute_detailed_diff_hunks(base, current);
        assert_eq!(hunks.len(), 2);

        // Hunk 0 is modified lines 2..=3 (0-based 1..=2).
        assert_eq!(find_hunk_at_line(&hunks, 0), Some(0));
        assert_eq!(find_hunk_at_line(&hunks, 1), Some(0));
        assert_eq!(find_hunk_at_line(&hunks, 2), Some(0));
        assert_eq!(find_hunk_at_line(&hunks, 3), Some(0));

        // Hunk 1 is pure deletion of "8" after line 7 (new_start_1based = 7, 0-based anchor 7).
        assert_eq!(find_hunk_at_line(&hunks, 6), Some(1));
        assert_eq!(find_hunk_at_line(&hunks, 7), Some(1));
        assert_eq!(find_hunk_at_line(&hunks, 8), Some(1));

        assert_eq!(find_hunk_at_line(&[], 0), None);
    }

    #[test]
    fn build_unified_patch_for_hunk_matches_unidiff_zero_format() {
        let base = "alpha\nbeta\ngamma\n";
        let current = "alpha\nBETA\nBETA2\ngamma\n";
        let hunks = compute_detailed_diff_hunks(base, current);
        assert_eq!(hunks.len(), 1);

        let patch = build_unified_patch_for_hunk("src\\main.rs", &hunks[0]);
        assert_eq!(
            patch,
            "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -2,1 +2,2 @@\n-beta\n+BETA\n+BETA2\n"
        );

        // Pure insertion at top should emit @@ -0,0 +1,1 @@
        let ins_hunks = compute_detailed_diff_hunks("a\n", "header\na\n");
        assert_eq!(ins_hunks.len(), 1);
        let ins_patch = build_unified_patch_for_hunk("./README.md", &ins_hunks[0]);
        assert_eq!(
            ins_patch,
            "--- a/README.md\n+++ b/README.md\n@@ -0,0 +1,1 @@\n+header\n"
        );

        // Pure deletion at top should emit @@ -1,1 +0,0 @@
        let del_hunks = compute_detailed_diff_hunks("header\na\n", "a\n");
        assert_eq!(del_hunks.len(), 1);
        let del_patch = build_unified_patch_for_hunk("README.md", &del_hunks[0]);
        assert_eq!(
            del_patch,
            "--- a/README.md\n+++ b/README.md\n@@ -1,1 +0,0 @@\n-header\n"
        );
    }

    #[test]
    fn large_file_fallback_handles_over_4000_changed_lines_without_panic() {
        let base: String = (0..2500).map(|i| format!("old_{i}\n")).collect();
        let current: String = (0..2500).map(|i| format!("new_{i}\n")).collect();
        let hunks = compute_detailed_diff_hunks(&base, &current);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].kind, DetailedHunkKind::Modified);
        assert_eq!(hunks[0].old_count, 2500);
        assert_eq!(hunks[0].new_count, 2500);
        assert_eq!(revert_hunk_in_text(&current, &hunks[0]), base);
    }
}
