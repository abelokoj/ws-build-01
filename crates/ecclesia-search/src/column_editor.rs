//! Column editor with virtual-space padding and live ghost-text preview.
//!
//! Mirrors Notepad++'s Column Editor (`Alt+C`): inserts constant text or
//! auto-incrementing numbers across a contiguous range of lines at a target
//! character column, padding shorter lines with spaces as needed.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::line_ops::{rejoin_lines, split_lines_meta};

/// Numeric base used when formatting generated numbers in [`ColumnSpec::Number`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Radix {
    /// Base 10 (`0-9`).
    #[default]
    Decimal,
    /// Base 16 with uppercase digits (`0-9`, `A-F`).
    HexUpper,
    /// Base 16 with lowercase digits (`0-9`, `a-f`).
    HexLower,
    /// Base 8 (`0-7`).
    Octal,
    /// Base 2 (`0-1`).
    Binary,
}

/// Padding strategy for formatted numbers in [`ColumnSpec::Number`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Padding {
    /// Emit the natural width without padding.
    #[default]
    None,
    /// Left-pad with `'0'` to at least the specified character width.
    LeadingZeros(usize),
    /// Left-pad with `' '` to at least the specified character width.
    LeadingSpaces(usize),
}

/// Specification of values inserted into each selected line by the column editor.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColumnSpec {
    /// Insert the same literal string on every line.
    Text(String),
    /// Insert a formatted numeric sequence across the selected lines.
    Number {
        /// Starting value for the first line.
        initial: i128,
        /// Signed increment applied after each `repeat` block (may be negative or zero).
        step: i128,
        /// Number of consecutive lines that receive each value before stepping (`0` is clamped to `1`).
        repeat: usize,
        /// Numeric base for formatting.
        radix: Radix,
        /// Optional minimum-width left padding.
        padding: Padding,
    },
}

/// Generates the exact per-line strings that [`apply_column_edit`] will insert.
///
/// Intended for rendering live ghost-text previews while the user adjusts
/// column editor parameters. Uses `i128` saturating arithmetic and clamps
/// `repeat == 0` to `1`.
#[must_use]
pub fn preview_column_values(line_count: usize, spec: &ColumnSpec) -> Vec<String> {
    let mut out = Vec::with_capacity(line_count);
    match spec {
        ColumnSpec::Text(text) => {
            for _ in 0..line_count {
                out.push(text.clone());
            }
        }
        ColumnSpec::Number {
            initial,
            step,
            repeat,
            radix,
            padding,
        } => {
            let effective_repeat = (*repeat).max(1);
            for idx in 0..line_count {
                let step_count = i128::try_from(idx / effective_repeat).unwrap_or(i128::MAX);
                let delta = step.saturating_mul(step_count);
                let value = initial.saturating_add(delta);
                out.push(format_column_number(value, *radix, *padding));
            }
        }
    }
    out
}

fn format_column_number(value: i128, radix: Radix, padding: Padding) -> String {
    let is_negative = value < 0;
    let magnitude = value.unsigned_abs();
    let digits = match radix {
        Radix::Decimal => format!("{magnitude}"),
        Radix::HexUpper => format!("{magnitude:X}"),
        Radix::HexLower => format!("{magnitude:x}"),
        Radix::Octal => format!("{magnitude:o}"),
        Radix::Binary => format!("{magnitude:b}"),
    };

    match padding {
        Padding::None => {
            if is_negative {
                format!("-{digits}")
            } else {
                digits
            }
        }
        Padding::LeadingZeros(width) => {
            let prefix = if is_negative { "-" } else { "" };
            let needed = width.saturating_sub(prefix.len() + digits.len());
            if needed == 0 {
                format!("{prefix}{digits}")
            } else {
                let mut buf = String::with_capacity(prefix.len() + needed + digits.len());
                buf.push_str(prefix);
                for _ in 0..needed {
                    buf.push('0');
                }
                buf.push_str(&digits);
                buf
            }
        }
        Padding::LeadingSpaces(width) => {
            let raw_len = digits.len() + usize::from(is_negative);
            let needed = width.saturating_sub(raw_len);
            let mut buf = String::with_capacity(needed + raw_len);
            for _ in 0..needed {
                buf.push(' ');
            }
            if is_negative {
                buf.push('-');
            }
            buf.push_str(&digits);
            buf
        }
    }
}

/// Inserts values produced by `spec` at `column_char_idx` across `line_range` (0-based inclusive).
///
/// Lines shorter than `column_char_idx` are right-padded with spaces up to
/// `column_char_idx` before inserting the generated value. Preserves the input's
/// detected line endings and trailing newline.
#[must_use]
pub fn apply_column_edit(
    text: &str,
    line_range: RangeInclusive<usize>,
    column_char_idx: usize,
    spec: &ColumnSpec,
) -> String {
    let start_line = *line_range.start();
    let end_line = *line_range.end();
    if start_line > end_line {
        return text.to_owned();
    }

    let (raw_lines, eol, trailing) = split_lines_meta(text);
    let mut lines: Vec<String> = if raw_lines.is_empty() {
        if start_line == 0 {
            vec![String::new()]
        } else {
            return String::new();
        }
    } else {
        raw_lines.into_iter().map(str::to_owned).collect()
    };

    if start_line >= lines.len() {
        return text.to_owned();
    }
    let clamped_end = end_line.min(lines.len() - 1);
    let count = clamped_end - start_line + 1;
    let insertions = preview_column_values(count, spec);

    for (offset, insertion) in insertions.iter().enumerate() {
        let line_idx = start_line + offset;
        let line = &lines[line_idx];
        let char_len = line.chars().count();
        let updated = if column_char_idx <= char_len {
            let byte_idx = line
                .char_indices()
                .nth(column_char_idx)
                .map_or(line.len(), |(b, _)| b);
            let mut buf = String::with_capacity(line.len() + insertion.len());
            buf.push_str(&line[..byte_idx]);
            buf.push_str(insertion);
            buf.push_str(&line[byte_idx..]);
            buf
        } else {
            let pad = column_char_idx - char_len;
            let mut buf = String::with_capacity(line.len() + pad + insertion.len());
            buf.push_str(line);
            for _ in 0..pad {
                buf.push(' ');
            }
            buf.push_str(insertion);
            buf
        };
        lines[line_idx] = updated;
    }

    rejoin_lines(&lines, eol, trailing)
}
