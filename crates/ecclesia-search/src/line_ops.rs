//! Line-oriented text manipulation operations.
//!
//! All transformations preserve the input's detected line-ending style (`\r\n`
//! vs `\n`) and trailing newline presence unless the result becomes empty.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Error returned by fallible line operations.
#[derive(Debug, Error)]
#[error("invalid regular expression: {message}")]
pub struct LineOpError {
    message: String,
    #[source]
    source: regex::Error,
}

impl From<regex::Error> for LineOpError {
    fn from(source: regex::Error) -> Self {
        Self {
            message: source.to_string(),
            source,
        }
    }
}

/// Direction for line sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SortOrder {
    /// Smallest to largest (A-Z, 0-9).
    #[default]
    Ascending,
    /// Largest to smallest (Z-A, 9-0).
    Descending,
}

/// Comparison criterion used by [`sort_lines`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SortKind {
    /// Standard Unicode scalar (code-point) lexicographical order.
    #[default]
    Lexicographical,
    /// Case-insensitive lexicographical order with exact tie-breaking.
    CaseInsensitive,
    /// Human natural order where embedded digit runs compare numerically (`file2` < `file10`).
    Natural,
    /// Leading signed integer order; non-numeric lines sort after numeric lines.
    Integer,
    /// Leading decimal floating-point order; non-numeric lines sort after numeric lines.
    Decimal,
    /// Sort by character count per line.
    LineLength,
    /// Sort by the substring spanning the half-open character range `[start, end)`.
    ColumnRange(usize, usize),
}

/// Deduplication strategy for [`remove_duplicate_lines`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DuplicateMode {
    /// Keep the first occurrence of every distinct line, preserving original order.
    #[default]
    AllPreservingOrder,
    /// Remove only lines identical to the immediately preceding line.
    ConsecutiveOnly,
    /// Keep one copy (in first-seen order) of lines that appear more than once.
    KeepOnlyDuplicates,
}

/// Criteria for empty-line removal in [`remove_empty_lines`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum EmptyMode {
    /// Remove only zero-length lines.
    #[default]
    StrictlyEmpty,
    /// Remove lines that are empty or contain only Unicode whitespace.
    WhitespaceOnly,
}

/// Which end(s) of each line to trim in [`trim_whitespace`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TrimSide {
    /// Trim whitespace from the start of each line.
    Leading,
    /// Trim whitespace from the end of each line.
    #[default]
    Trailing,
    /// Trim whitespace from both ends of each line.
    Both,
}

/// Selection policy for [`filter_lines_regex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FilterKeep {
    /// Retain lines that match the regular expression.
    #[default]
    Matching,
    /// Retain lines that do not match the regular expression.
    NonMatching,
}

/// Splits text into lines while capturing EOL style and trailing-newline presence.
pub(crate) fn split_lines_meta(text: &str) -> (Vec<&str>, &'static str, bool) {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if text.is_empty() {
        return (Vec::new(), eol, false);
    }
    let trailing_newline = text.ends_with('\n');
    let lines: Vec<&str> = text.lines().collect();
    (lines, eol, trailing_newline)
}

/// Rejoins lines using the original EOL style and trailing-newline preference.
pub(crate) fn rejoin_lines<S: AsRef<str>>(
    lines: &[S],
    eol: &str,
    trailing_newline: bool,
) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let total_len: usize = lines.iter().map(|s| s.as_ref().len()).sum::<usize>()
        + eol.len().saturating_mul(lines.len());
    let mut out = String::with_capacity(total_len);
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push_str(eol);
        }
        out.push_str(line.as_ref());
    }
    if trailing_newline {
        out.push_str(eol);
    }
    out
}

/// Sorts the lines of `text` according to `kind` and `order`.
#[must_use]
pub fn sort_lines(text: &str, kind: SortKind, order: SortOrder) -> String {
    let (mut lines, eol, trailing) = split_lines_meta(text);
    if lines.len() <= 1 {
        return text.to_owned();
    }

    lines.sort_by(|a, b| {
        let base = compare_lines(a, b, kind);
        match order {
            SortOrder::Ascending => base,
            SortOrder::Descending => base.reverse(),
        }
    });

    rejoin_lines(&lines, eol, trailing)
}

fn compare_lines(a: &str, b: &str, kind: SortKind) -> Ordering {
    match kind {
        SortKind::Lexicographical => a.cmp(b),
        SortKind::CaseInsensitive => a
            .to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b)),
        SortKind::Natural => compare_natural(a, b),
        SortKind::Integer => match (extract_leading_i128(a), extract_leading_i128(b)) {
            (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        },
        SortKind::Decimal => match (extract_leading_f64(a), extract_leading_f64(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y).then_with(|| a.cmp(b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        },
        SortKind::LineLength => a
            .chars()
            .count()
            .cmp(&b.chars().count())
            .then_with(|| a.cmp(b)),
        SortKind::ColumnRange(start, end) => {
            let sa = slice_char_range(a, start, end);
            let sb = slice_char_range(b, start, end);
            sa.cmp(sb).then_with(|| a.cmp(b))
        }
    }
}

fn slice_char_range(line: &str, start: usize, end: usize) -> &str {
    if start >= end {
        return "";
    }
    let mut byte_start = line.len();
    let mut byte_end = line.len();
    for (char_idx, (byte_idx, _)) in line.char_indices().enumerate() {
        if char_idx == start {
            byte_start = byte_idx;
        }
        if char_idx == end {
            byte_end = byte_idx;
            break;
        }
    }
    if byte_start >= byte_end {
        ""
    } else {
        &line[byte_start..byte_end]
    }
}

fn extract_leading_i128(line: &str) -> Option<i128> {
    let trimmed = line.trim_start();
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = 0;
    if matches!(bytes[0], b'+' | b'-') {
        idx = 1;
    }
    let digit_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx == digit_start {
        return None;
    }
    trimmed[..idx].parse::<i128>().ok()
}

fn extract_leading_f64(line: &str) -> Option<f64> {
    let trimmed = line.trim_start();
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = 0;
    if matches!(bytes[0], b'+' | b'-') {
        idx = 1;
    }
    let mut saw_digit = false;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        saw_digit = true;
        idx += 1;
    }
    if idx < bytes.len() && bytes[idx] == b'.' {
        idx += 1;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            saw_digit = true;
            idx += 1;
        }
    }
    if !saw_digit {
        return None;
    }
    if idx < bytes.len() && matches!(bytes[idx], b'e' | b'E') {
        let exp_start = idx;
        idx += 1;
        if idx < bytes.len() && matches!(bytes[idx], b'+' | b'-') {
            idx += 1;
        }
        let exp_digits_start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == exp_digits_start {
            idx = exp_start;
        }
    }
    let parsed = trimmed[..idx].parse::<f64>().ok()?;
    parsed.is_finite().then_some(parsed)
}

fn compare_natural(a: &str, b: &str) -> Ordering {
    let mut ia = 0;
    let mut ib = 0;
    let ab = a.as_bytes();
    let bb = b.as_bytes();

    while ia < ab.len() && ib < bb.len() {
        if ab[ia].is_ascii_digit() && bb[ib].is_ascii_digit() {
            let a_start = ia;
            while ia < ab.len() && ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let b_start = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let a_num = &a[a_start..ia];
            let b_num = &b[b_start..ib];
            let a_sig = a_num.trim_start_matches('0');
            let b_sig = b_num.trim_start_matches('0');
            let ord = a_sig
                .len()
                .cmp(&b_sig.len())
                .then_with(|| a_sig.cmp(b_sig))
                .then_with(|| a_num.len().cmp(&b_num.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ca = a[ia..].chars().next();
            let cb = b[ib..].chars().next();
            let (Some(ca), Some(cb)) = (ca, cb) else {
                break;
            };
            let la = ca.to_lowercase();
            let lb = cb.to_lowercase();
            let ord = la.cmp(lb);
            if ord != Ordering::Equal {
                return ord;
            }
            ia += ca.len_utf8();
            ib += cb.len_utf8();
        }
    }

    (ab.len() - ia).cmp(&(bb.len() - ib)).then_with(|| a.cmp(b))
}

/// Removes or filters duplicate lines according to `mode`.
#[must_use]
pub fn remove_duplicate_lines(text: &str, mode: DuplicateMode) -> String {
    let (lines, eol, trailing) = split_lines_meta(text);
    if lines.is_empty() {
        return String::new();
    }

    let kept: Vec<&str> = match mode {
        DuplicateMode::AllPreservingOrder => {
            let mut seen = HashSet::with_capacity(lines.len());
            lines
                .into_iter()
                .filter(|line| seen.insert(*line))
                .collect()
        }
        DuplicateMode::ConsecutiveOnly => {
            let mut result = Vec::with_capacity(lines.len());
            let mut prev: Option<&str> = None;
            for line in lines {
                if prev != Some(line) {
                    result.push(line);
                    prev = Some(line);
                }
            }
            result
        }
        DuplicateMode::KeepOnlyDuplicates => {
            let mut counts: HashMap<&str, usize> = HashMap::with_capacity(lines.len());
            for line in &lines {
                *counts.entry(*line).or_insert(0) += 1;
            }
            let mut emitted = HashSet::new();
            lines
                .into_iter()
                .filter(|line| counts.get(line).copied().unwrap_or(0) > 1 && emitted.insert(*line))
                .collect()
        }
    };

    rejoin_lines(&kept, eol, trailing)
}

/// Removes empty or whitespace-only lines from `text`.
#[must_use]
pub fn remove_empty_lines(text: &str, mode: EmptyMode) -> String {
    let (lines, eol, trailing) = split_lines_meta(text);
    if lines.is_empty() {
        return String::new();
    }

    let kept: Vec<&str> = lines
        .into_iter()
        .filter(|line| match mode {
            EmptyMode::StrictlyEmpty => !line.is_empty(),
            EmptyMode::WhitespaceOnly => !line.trim().is_empty(),
        })
        .collect();

    rejoin_lines(&kept, eol, trailing)
}

/// Reverses the order of lines in `text`.
#[must_use]
pub fn reverse_lines(text: &str) -> String {
    let (mut lines, eol, trailing) = split_lines_meta(text);
    if lines.len() <= 1 {
        return text.to_owned();
    }
    lines.reverse();
    rejoin_lines(&lines, eol, trailing)
}

/// Joins all lines in `text` into a single line separated by `separator`.
#[must_use]
pub fn join_lines(text: &str, separator: &str) -> String {
    let (lines, _, _) = split_lines_meta(text);
    lines.join(separator)
}

/// Wraps every line in `text` so that no output line exceeds `max_width` characters.
///
/// Prefers breaking at whitespace boundaries when one exists inside the window;
/// otherwise performs a hard break at `max_width` characters. Returns `text`
/// unchanged when `max_width == 0`.
#[must_use]
pub fn split_lines_at_width(text: &str, max_width: usize) -> String {
    if max_width == 0 || text.is_empty() {
        return text.to_owned();
    }
    let (lines, eol, trailing) = split_lines_meta(text);
    let mut wrapped: Vec<String> = Vec::with_capacity(lines.len());

    for line in lines {
        if line.is_empty() {
            wrapped.push(String::new());
            continue;
        }
        let mut rest = line;
        while !rest.is_empty() {
            let mut split_at: Option<(usize, char)> = None;
            let mut last_ws_byte: Option<(usize, usize)> = None;
            for (char_idx, (byte_idx, ch)) in rest.char_indices().enumerate() {
                if char_idx == max_width {
                    split_at = Some((byte_idx, ch));
                    break;
                }
                if ch.is_whitespace() {
                    last_ws_byte = Some((byte_idx, byte_idx + ch.len_utf8()));
                }
            }
            let Some((split_byte, next_ch)) = split_at else {
                wrapped.push(rest.to_owned());
                break;
            };
            // Check if the character right at `max_width` is itself whitespace.
            if next_ch.is_whitespace() {
                wrapped.push(rest[..split_byte].to_owned());
                rest = &rest[split_byte + next_ch.len_utf8()..];
                continue;
            }
            if let Some((ws_start, ws_end)) = last_ws_byte
                && ws_start > 0
            {
                wrapped.push(rest[..ws_start].to_owned());
                rest = &rest[ws_end..];
            } else {
                wrapped.push(rest[..split_byte].to_owned());
                rest = &rest[split_byte..];
            }
        }
    }

    rejoin_lines(&wrapped, eol, trailing)
}

/// Trims leading, trailing, or both sides of whitespace on every line.
#[must_use]
pub fn trim_whitespace(text: &str, side: TrimSide) -> String {
    let (lines, eol, trailing) = split_lines_meta(text);
    if lines.is_empty() {
        return String::new();
    }
    let trimmed: Vec<&str> = lines
        .into_iter()
        .map(|line| match side {
            TrimSide::Leading => line.trim_start(),
            TrimSide::Trailing => line.trim_end(),
            TrimSide::Both => line.trim(),
        })
        .collect();
    rejoin_lines(&trimmed, eol, trailing)
}

/// Expands tab characters (`\t`) into spaces aligned to `tab_width`-column tab stops.
///
/// Returns `text` unchanged when `tab_width == 0`.
#[must_use]
pub fn tabs_to_spaces(text: &str, tab_width: usize) -> String {
    if tab_width == 0 || !text.contains('\t') {
        return text.to_owned();
    }
    let (lines, eol, trailing) = split_lines_meta(text);
    let expanded: Vec<String> = lines
        .into_iter()
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            let mut col = 0usize;
            for ch in line.chars() {
                if ch == '\t' {
                    let spaces = tab_width - (col % tab_width);
                    for _ in 0..spaces {
                        out.push(' ');
                    }
                    col += spaces;
                } else {
                    out.push(ch);
                    col += 1;
                }
            }
            out
        })
        .collect();
    rejoin_lines(&expanded, eol, trailing)
}

/// Converts runs of spaces that reach a `tab_width`-column tab stop into `\t`.
///
/// Single spaces before a tab stop are left intact when `tab_width > 1` so
/// ordinary inter-word spacing is not corrupted. Returns `text` unchanged when
/// `tab_width == 0`.
#[must_use]
pub fn spaces_to_tabs(text: &str, tab_width: usize) -> String {
    if tab_width == 0 || !text.contains(' ') {
        return text.to_owned();
    }
    let min_spaces_for_tab = if tab_width == 1 { 1 } else { 2 };
    let (lines, eol, trailing) = split_lines_meta(text);
    let collapsed: Vec<String> = lines
        .into_iter()
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            let mut col = 0usize;
            let mut pending_spaces = 0usize;
            for ch in line.chars() {
                if ch == ' ' {
                    pending_spaces += 1;
                    col += 1;
                    if col.is_multiple_of(tab_width) {
                        if pending_spaces >= min_spaces_for_tab {
                            out.push('\t');
                        } else {
                            for _ in 0..pending_spaces {
                                out.push(' ');
                            }
                        }
                        pending_spaces = 0;
                    }
                } else if ch == '\t' {
                    pending_spaces = 0;
                    out.push('\t');
                    col += tab_width - (col % tab_width);
                } else {
                    for _ in 0..pending_spaces {
                        out.push(' ');
                    }
                    pending_spaces = 0;
                    out.push(ch);
                    col += 1;
                }
            }
            for _ in 0..pending_spaces {
                out.push(' ');
            }
            out
        })
        .collect();
    rejoin_lines(&collapsed, eol, trailing)
}

/// Strips Unicode and ASCII control characters while preserving `\n`, `\r`, and `\t`.
#[must_use]
pub fn strip_control_chars(text: &str) -> String {
    text.chars()
        .filter(|&ch| matches!(ch, '\n' | '\r' | '\t') || !ch.is_control())
        .collect()
}

/// Keeps either lines matching or not matching `pattern`.
///
/// # Errors
///
/// Returns [`LineOpError`] if `pattern` is not a valid regular expression.
pub fn filter_lines_regex(
    text: &str,
    pattern: &str,
    keep: FilterKeep,
) -> Result<String, LineOpError> {
    let re = Regex::new(pattern)?;
    let (lines, eol, trailing) = split_lines_meta(text);
    if lines.is_empty() {
        return Ok(String::new());
    }
    let filtered: Vec<&str> = lines
        .into_iter()
        .filter(|line| match keep {
            FilterKeep::Matching => re.is_match(line),
            FilterKeep::NonMatching => !re.is_match(line),
        })
        .collect();
    Ok(rejoin_lines(&filtered, eol, trailing))
}
