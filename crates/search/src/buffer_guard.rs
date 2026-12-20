//! Big-file auto-guard, active indentation scope calculation, and Zen focus dimming ranges.
//!
//! These pure functions help the editor gracefully degrade heavy features on huge
//! files and compute visual scope and focus spans around the cursor.

use serde::{Deserialize, Serialize};

/// Byte-size threshold at or above which a buffer triggers big-file protection (2 MiB).
pub const BIG_FILE_BYTES_THRESHOLD: usize = 2 * 1024 * 1024;

/// Line-count threshold at or above which a buffer triggers big-file protection.
pub const BIG_FILE_LINES_THRESHOLD: usize = 20_000;

/// Tab expansion width in columns when measuring leading indentation.
const TAB_WIDTH_COLS: usize = 4;

/// Classification result produced by [`classify_big_file`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BigFileStatus {
    /// Whether the buffer meets or exceeds a big-file threshold.
    pub is_big_file: bool,
    /// Total UTF-8 byte length of the buffer.
    pub bytes: usize,
    /// Total number of lines in the buffer (`0` for empty input).
    pub lines: usize,
    /// Human-readable reason explaining why big-file guard activated, if any.
    pub reason: Option<String>,
}

/// Active indentation scope spanning the cursor line for indent guides and scope highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IndentScope {
    /// Inclusive zero-based first line of the indented block.
    pub start_line: u32,
    /// Inclusive zero-based last line of the indented block.
    pub end_line: u32,
    /// Leading indentation width in columns (tabs expanded to 4 columns).
    pub indent_cols: usize,
}

/// Classifies whether `text` exceeds big-file byte or line thresholds.
///
/// A buffer is marked as a big file when its UTF-8 byte length is at least
/// [`BIG_FILE_BYTES_THRESHOLD`] or its line count is at least
/// [`BIG_FILE_LINES_THRESHOLD`].
#[must_use]
pub fn classify_big_file(text: &str) -> BigFileStatus {
    let bytes = text.len();
    let lines = text.lines().count();

    let exceeds_bytes = bytes >= BIG_FILE_BYTES_THRESHOLD;
    let exceeds_lines = lines >= BIG_FILE_LINES_THRESHOLD;
    let is_big_file = exceeds_bytes || exceeds_lines;

    let reason = match (exceeds_bytes, exceeds_lines) {
        (true, true) => Some(format!(
            "file exceeds both size ({bytes} bytes >= {BIG_FILE_BYTES_THRESHOLD}) and line ({lines} lines >= {BIG_FILE_LINES_THRESHOLD}) thresholds"
        )),
        (true, false) => Some(format!(
            "file size {bytes} bytes meets or exceeds {BIG_FILE_BYTES_THRESHOLD}-byte threshold"
        )),
        (false, true) => Some(format!(
            "file line count {lines} meets or exceeds {BIG_FILE_LINES_THRESHOLD}-line threshold"
        )),
        (false, false) => None,
    };

    BigFileStatus {
        is_big_file,
        bytes,
        lines,
        reason,
    }
}

/// Measures leading indentation in columns, returning `None` for blank/whitespace-only lines.
fn measure_indent_cols(line: &str) -> Option<usize> {
    let mut cols = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => cols += 1,
            '\t' => cols += TAB_WIDTH_COLS,
            '\r' => {}
            _ => return Some(cols),
        }
    }
    None
}

/// Computes the active indented block spanning `cursor_line` for indent guides and scope overlays.
///
/// Returns `None` when `text` is empty, `cursor_line` is out of bounds, or the
/// cursor resides at top-level indentation (`0` columns) or on a blank line
/// outside any indented block.
#[must_use]
pub fn compute_active_indent_scope(text: &str, cursor_line: u32) -> Option<IndentScope> {
    if text.is_empty() {
        return None;
    }

    let lines: Vec<&str> = text.split('\n').collect();
    let cur = usize::try_from(cursor_line).ok()?;
    if cur >= lines.len() {
        return None;
    }

    let indents: Vec<Option<usize>> = lines.iter().map(|l| measure_indent_cols(l)).collect();

    let scope_indent = match indents[cur] {
        Some(0) => return None,
        Some(cols) => cols,
        None => {
            // On a blank line, inherit the enclosing indentation only if both the nearest
            // non-blank line above and below are indented.
            let prev = indents[..cur].iter().rev().flatten().copied().next()?;
            let next = indents[cur + 1..].iter().flatten().copied().next()?;
            let enclosing = prev.min(next);
            if enclosing == 0 {
                return None;
            }
            enclosing
        }
    };

    let mut start = cur;
    while start > 0 {
        match indents[start - 1] {
            None => start -= 1,
            Some(cols) if cols >= scope_indent => start -= 1,
            Some(_) => break,
        }
    }

    let mut end = cur;
    while end + 1 < indents.len() {
        match indents[end + 1] {
            None => end += 1,
            Some(cols) if cols >= scope_indent => end += 1,
            Some(_) => break,
        }
    }

    // Trim leading/trailing blank lines outside the block while keeping `cur` included.
    while start < cur && indents[start].is_none() {
        start += 1;
    }
    while end > cur && indents[end].is_none() {
        end -= 1;
    }

    Some(IndentScope {
        start_line: u32::try_from(start).unwrap_or(u32::MAX),
        end_line: u32::try_from(end).unwrap_or(u32::MAX),
        indent_cols: scope_indent,
    })
}

/// Computes the inclusive zero-based `(start_line, end_line)` paragraph range
/// around `cursor_line` for Zen / focus dimming.
///
/// Non-blank contiguous lines surrounding `cursor_line` remain un-dimmed. If the
/// cursor is on a blank line, returns `(clamped_cursor, clamped_cursor)` so the
/// active typing line stays bright while neighboring paragraphs dim.
#[must_use]
pub fn compute_focus_paragraph_range(text: &str, cursor_line: u32) -> (u32, u32) {
    if text.is_empty() {
        return (0, 0);
    }

    let lines: Vec<&str> = text.split('\n').collect();
    let max_idx = lines.len().saturating_sub(1);
    let cur = usize::try_from(cursor_line).unwrap_or(max_idx).min(max_idx);

    if lines[cur].trim().is_empty() {
        let clamped = u32::try_from(cur).unwrap_or(u32::MAX);
        return (clamped, clamped);
    }

    let mut start = cur;
    while start > 0 && !lines[start - 1].trim().is_empty() {
        start -= 1;
    }

    let mut end = cur;
    while end + 1 < lines.len() && !lines[end + 1].trim().is_empty() {
        end += 1;
    }

    (
        u32::try_from(start).unwrap_or(u32::MAX),
        u32::try_from(end).unwrap_or(u32::MAX),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_big_file_detects_normal_bytes_and_lines() {
        let small = classify_big_file("hello\nworld\n");
        assert!(!small.is_big_file);
        assert_eq!(small.bytes, 12);
        assert_eq!(small.lines, 2);
        assert!(small.reason.is_none());

        let big_bytes_text = "x".repeat(BIG_FILE_BYTES_THRESHOLD);
        let big_bytes = classify_big_file(&big_bytes_text);
        assert!(big_bytes.is_big_file);
        assert_eq!(big_bytes.bytes, BIG_FILE_BYTES_THRESHOLD);
        assert!(
            big_bytes
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("size"))
        );

        let many_lines_text = "a\n".repeat(BIG_FILE_LINES_THRESHOLD);
        let many_lines = classify_big_file(&many_lines_text);
        assert!(many_lines.is_big_file);
        assert_eq!(many_lines.lines, BIG_FILE_LINES_THRESHOLD);
        assert!(
            many_lines
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("line"))
        );
    }

    #[test]
    fn compute_active_indent_scope_tracks_nested_blocks_tabs_and_blank_lines() {
        let code = concat!(
            "fn main() {\n",    // 0
            "    let x = 1;\n", // 1
            "\n",               // 2 (blank inside 4-col scope)
            "    if x > 0 {\n", // 3
            "        a();\n",   // 4
            "        b();\n",   // 5
            "    }\n",          // 6
            "    let y = 2;\n", // 7
            "}\n",              // 8
            "\n",               // 9 (blank between top-level functions)
            "fn other() {\n",   // 10
            "\tdo_work();\n",   // 11 (tab = 4 cols)
            "}\n",              // 12
        );

        assert_eq!(compute_active_indent_scope(code, 0), None);
        assert_eq!(
            compute_active_indent_scope(code, 1),
            Some(IndentScope {
                start_line: 1,
                end_line: 7,
                indent_cols: 4,
            })
        );
        assert_eq!(
            compute_active_indent_scope(code, 2),
            Some(IndentScope {
                start_line: 1,
                end_line: 7,
                indent_cols: 4,
            })
        );
        assert_eq!(
            compute_active_indent_scope(code, 4),
            Some(IndentScope {
                start_line: 4,
                end_line: 5,
                indent_cols: 8,
            })
        );
        assert_eq!(compute_active_indent_scope(code, 9), None);
        assert_eq!(
            compute_active_indent_scope(code, 11),
            Some(IndentScope {
                start_line: 11,
                end_line: 11,
                indent_cols: 4,
            })
        );
        assert_eq!(compute_active_indent_scope(code, 999), None);
    }

    #[test]
    fn compute_focus_paragraph_range_isolates_active_paragraph() {
        let doc = concat!(
            "First paragraph line 1.\n",  // 0
            "First paragraph line 2.\n",  // 1
            "\n",                         // 2
            "Second paragraph line 1.\n", // 3
            "Second paragraph line 2.\n", // 4
            "Second paragraph line 3.\n", // 5
            "   \n",                      // 6
            "Third paragraph.",           // 7
        );

        assert_eq!(compute_focus_paragraph_range(doc, 0), (0, 1));
        assert_eq!(compute_focus_paragraph_range(doc, 1), (0, 1));
        assert_eq!(compute_focus_paragraph_range(doc, 2), (2, 2));
        assert_eq!(compute_focus_paragraph_range(doc, 4), (3, 5));
        assert_eq!(compute_focus_paragraph_range(doc, 6), (6, 6));
        assert_eq!(compute_focus_paragraph_range(doc, 7), (7, 7));
        assert_eq!(compute_focus_paragraph_range(doc, 99), (7, 7));
        assert_eq!(compute_focus_paragraph_range("", 0), (0, 0));
    }
}
