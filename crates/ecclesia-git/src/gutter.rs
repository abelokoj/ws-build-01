//! Real-time line diff computation and minimal unified patch synthesis.
//!
//! Uses `imara-diff`'s Histogram algorithm with indentation-aware post-processing to
//! produce gutter diff hunks and synthesize `git apply --cached --unidiff-zero` patches
//! for granular hunk and line-range staging or unstaging.

use std::fmt::Write as _;
use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};
use serde::{Deserialize, Serialize};

/// Classification of a contiguous diff hunk for editor gutter rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HunkKind {
    /// Pure line insertion with no removed lines on the index side.
    Added,
    /// Replacement of one or more index lines with one or more working lines.
    Modified,
    /// Pure line deletion with no added lines on the working side.
    Deleted,
}

/// Direction of a synthesized unified diff patch for `git apply --cached --unidiff-zero`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PatchDirection {
    /// Applies working-buffer changes onto the Git index (staging).
    Stage,
    /// Reverts staged changes from the Git index back toward `HEAD` (unstaging).
    Unstage,
}

/// A single contiguous diff hunk between a `before` snapshot and an `after` snapshot.
///
/// Line indices are 0-based half-open ranges (`start..end`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GutterHunk {
    /// Whether this hunk represents an addition, modification, or deletion.
    pub kind: HunkKind,
    /// 0-based start line index in the `before` text.
    pub before_start: u32,
    /// 0-based exclusive end line index in the `before` text.
    pub before_end: u32,
    /// 0-based start line index in the `after` text.
    pub after_start: u32,
    /// 0-based exclusive end line index in the `after` text.
    pub after_end: u32,
}

impl GutterHunk {
    /// Returns the number of lines spanned in the `before` text.
    #[must_use]
    pub fn before_len(&self) -> u32 {
        self.before_end.saturating_sub(self.before_start)
    }

    /// Returns the number of lines spanned in the `after` text.
    #[must_use]
    pub fn after_len(&self) -> u32 {
        self.after_end.saturating_sub(self.after_start)
    }

    /// Returns the 0-based half-open line range in the `before` text.
    #[must_use]
    pub fn before_range(&self) -> Range<u32> {
        self.before_start..self.before_end
    }

    /// Returns the 0-based half-open line range in the `after` text.
    #[must_use]
    pub fn after_range(&self) -> Range<u32> {
        self.after_start..self.after_end
    }
}

/// Computes gutter diff hunks between `before` (index blob) and `after` (working buffer)
/// using `imara-diff`'s Histogram algorithm with line post-processing.
#[must_use]
pub fn compute_gutter_hunks(before: &str, after: &str) -> Vec<GutterHunk> {
    if before == after {
        return Vec::new();
    }

    let input = InternedInput::new(before, after);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    diff.hunks()
        .map(|hunk| {
            let kind = if hunk.is_pure_insertion() {
                HunkKind::Added
            } else if hunk.is_pure_removal() {
                HunkKind::Deleted
            } else {
                HunkKind::Modified
            };
            GutterHunk {
                kind,
                before_start: hunk.before.start,
                before_end: hunk.before.end,
                after_start: hunk.after.start,
                after_end: hunk.after.end,
            }
        })
        .collect()
}

/// Synthesizes a minimal unified diff patch (compatible with `git apply --cached --unidiff-zero`)
/// for a single [`GutterHunk`].
///
/// For [`PatchDirection::Stage`], the patch transforms `before` (index) toward `after` (working)
/// for the given hunk. For [`PatchDirection::Unstage`], the patch transforms `after` (staged
/// index) back toward `before` (`HEAD`) for the given hunk so it can be piped directly into
/// `git apply --cached --unidiff-zero` without `-R`.
///
/// Returns `None` if the hunk is empty or references out-of-bounds line indices.
#[must_use]
pub fn build_hunk_patch(
    rel_path: &str,
    before: &str,
    after: &str,
    hunk: &GutterHunk,
    direction: PatchDirection,
) -> Option<String> {
    if hunk.before_len() == 0 && hunk.after_len() == 0 {
        return None;
    }

    let before_lines = split_lines_preserving_newlines(before);
    let after_lines = split_lines_preserving_newlines(after);

    let (old_lines, new_lines, old_range, new_range) = match direction {
        PatchDirection::Stage => (
            &before_lines,
            &after_lines,
            hunk.before_start..hunk.before_end,
            hunk.after_start..hunk.after_end,
        ),
        PatchDirection::Unstage => (
            &after_lines,
            &before_lines,
            hunk.after_start..hunk.after_end,
            hunk.before_start..hunk.before_end,
        ),
    };

    let patch_hunk = PatchHunkSpec {
        old_range,
        new_range,
    };

    render_unified_patch(rel_path, old_lines, new_lines, &[patch_hunk])
}

/// Synthesizes a minimal unified diff patch (compatible with `git apply --cached --unidiff-zero`)
/// covering only the diff changes intersecting `selected_after_lines` (0-based half-open line
/// range in `after`).
///
/// Pure deletion hunks are included when their anchor line (`after_start`) lies inside
/// `selected_after_lines` (or equals `selected_after_lines.start` when the range is an empty
/// cursor range `line..line`).
///
/// Returns `None` if no diff hunk intersects `selected_after_lines`.
#[must_use]
pub fn build_line_range_patch(
    rel_path: &str,
    before: &str,
    after: &str,
    selected_after_lines: Range<u32>,
    direction: PatchDirection,
) -> Option<String> {
    let hunks = compute_gutter_hunks(before, after);
    if hunks.is_empty() {
        return None;
    }

    let before_lines = split_lines_preserving_newlines(before);
    let after_lines = split_lines_preserving_newlines(after);

    let mut selected_specs = Vec::new();
    for hunk in &hunks {
        if let Some((sub_before, sub_after)) =
            clip_hunk_to_after_selection(hunk, &selected_after_lines)
        {
            match direction {
                PatchDirection::Stage => selected_specs.push(PatchHunkSpec {
                    old_range: sub_before,
                    new_range: sub_after,
                }),
                PatchDirection::Unstage => selected_specs.push(PatchHunkSpec {
                    old_range: sub_after,
                    new_range: sub_before,
                }),
            }
        }
    }

    if selected_specs.is_empty() {
        return None;
    }

    match direction {
        PatchDirection::Stage => {
            render_unified_patch(rel_path, &before_lines, &after_lines, &selected_specs)
        }
        PatchDirection::Unstage => {
            render_unified_patch(rel_path, &after_lines, &before_lines, &selected_specs)
        }
    }
}

#[derive(Debug, Clone)]
struct PatchHunkSpec {
    old_range: Range<u32>,
    new_range: Range<u32>,
}

fn clip_hunk_to_after_selection(
    hunk: &GutterHunk,
    selection: &Range<u32>,
) -> Option<(Range<u32>, Range<u32>)> {
    match hunk.kind {
        HunkKind::Deleted => {
            let matches = if selection.is_empty() {
                hunk.after_start == selection.start
            } else {
                hunk.after_start >= selection.start && hunk.after_start < selection.end
            };
            if matches {
                Some((hunk.before_range(), hunk.after_range()))
            } else {
                None
            }
        }
        HunkKind::Added => {
            let sub_start = hunk.after_start.max(selection.start);
            let sub_end = hunk.after_end.min(selection.end);
            if sub_start < sub_end {
                Some((hunk.before_start..hunk.before_start, sub_start..sub_end))
            } else {
                None
            }
        }
        HunkKind::Modified => {
            let sub_after_start = hunk.after_start.max(selection.start);
            let sub_after_end = hunk.after_end.min(selection.end);
            if sub_after_start >= sub_after_end {
                return None;
            }

            if sub_after_start == hunk.after_start && sub_after_end == hunk.after_end {
                return Some((hunk.before_range(), hunk.after_range()));
            }

            let rel_start = sub_after_start - hunk.after_start;
            let rel_end = sub_after_end - hunk.after_start;
            let sub_before_start = (hunk.before_start + rel_start).min(hunk.before_end);
            let mut sub_before_end = (hunk.before_start + rel_end).min(hunk.before_end);

            // If the selection extends to the end of the modified hunk and more lines were
            // removed than added, include the trailing removed lines as well.
            if sub_after_end == hunk.after_end && sub_before_end < hunk.before_end {
                sub_before_end = hunk.before_end;
            }

            Some((
                sub_before_start..sub_before_end,
                sub_after_start..sub_after_end,
            ))
        }
    }
}

fn render_unified_patch(
    rel_path: &str,
    old_lines: &[&str],
    new_lines: &[&str],
    specs: &[PatchHunkSpec],
) -> Option<String> {
    let normalized = normalize_git_rel_path(rel_path)?;
    if normalized.is_empty() || specs.is_empty() {
        return None;
    }

    let mut out = String::new();
    let _ = writeln!(out, "diff --git a/{normalized} b/{normalized}");
    let _ = writeln!(out, "--- a/{normalized}");
    let _ = writeln!(out, "+++ b/{normalized}");

    // Track cumulative line-count delta across selected hunks so that the `+new_start`
    // coordinate matches the partially-patched target file (ignoring unselected hunks).
    let mut cumulative_delta: i64 = 0;

    for spec in specs {
        let old_start_idx = usize::try_from(spec.old_range.start).ok()?;
        let old_end_idx = usize::try_from(spec.old_range.end).ok()?;
        let new_start_idx = usize::try_from(spec.new_range.start).ok()?;
        let new_end_idx = usize::try_from(spec.new_range.end).ok()?;

        if old_start_idx > old_end_idx
            || old_end_idx > old_lines.len()
            || new_start_idx > new_end_idx
            || new_end_idx > new_lines.len()
        {
            return None;
        }

        let old_count = old_end_idx - old_start_idx;
        let new_count = new_end_idx - new_start_idx;
        if old_count == 0 && new_count == 0 {
            continue;
        }

        // Convert 0-based line indices into unified-diff `-U0` 1-based hunk coordinates.
        let old_header_start = if old_count == 0 {
            old_start_idx
        } else {
            old_start_idx + 1
        };

        let target_zero_based = i64::try_from(old_start_idx).ok()? + cumulative_delta;
        let target_zero_based = usize::try_from(target_zero_based).ok()?;
        let new_header_start = if new_count == 0 {
            target_zero_based
        } else {
            target_zero_based + 1
        };

        let _ = writeln!(
            out,
            "@@ -{old_header_start},{old_count} +{new_header_start},{new_count} @@"
        );

        for &line in &old_lines[old_start_idx..old_end_idx] {
            write_patch_line(&mut out, '-', line);
        }
        for &line in &new_lines[new_start_idx..new_end_idx] {
            write_patch_line(&mut out, '+', line);
        }

        cumulative_delta += i64::try_from(new_count).ok()? - i64::try_from(old_count).ok()?;
    }

    Some(out)
}

fn write_patch_line(out: &mut String, prefix: char, line: &str) {
    out.push(prefix);
    out.push_str(line);
    if !line.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
}

fn normalize_git_rel_path(path: &str) -> Option<String> {
    if path.contains(['\r', '\n', '\0']) {
        return None;
    }
    let replaced = path.replace('\\', "/");
    let stripped = replaced.trim_start_matches("./").trim_start_matches('/');
    let mut segments = Vec::new();
    for seg in stripped.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

fn split_lines_preserving_newlines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            lines.push(&text[start..=idx]);
            start = idx + 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}
