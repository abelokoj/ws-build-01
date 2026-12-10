//! Viewport-scoped `flash.nvim` label-jump search engine.
//!
//! Computes single-character, home-row-first jump labels for visible viewport lines with
//! smart-case matching, next-character collision avoidance, and exact UTF-8 / UTF-16 coordinates.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Home-row-first lowercase jump labels matching `flash.nvim` ergonomics.
pub const FLASH_LABELS: &[char] = &[
    'a', 's', 'd', 'f', 'j', 'k', 'l', 'g', 'h', 'w', 'e', 'r', 'u', 'i', 'o', 'q', 't', 'y', 'p',
    'z', 'x', 'c', 'v', 'b', 'n', 'm',
];

/// A labeled jump match within the visible editor viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FlashMatch {
    /// Single-character jump label assigned to this match.
    pub label: char,
    /// Zero-based line number in the document.
    pub line: u32,
    /// Zero-based column measured in UTF-16 code units from the start of `line`.
    pub col_utf16: u32,
    /// Inclusive starting UTF-8 byte offset in the source document.
    pub byte_start: usize,
    /// Exclusive ending UTF-8 byte offset in the source document.
    pub byte_end: usize,
}

/// Interactive state for a `flash.nvim` viewport label-jump session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlashJumpState {
    /// Whether label-jump mode is currently active.
    pub active: bool,
    /// Incremental search query typed by the user.
    pub query: String,
    /// Labeled matches computed for the active viewport.
    pub matches: Vec<FlashMatch>,
}

impl FlashJumpState {
    /// Creates an inactive [`FlashJumpState`] with an empty query and no matches.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Activates label-jump mode and resets any previous query and matches.
    pub fn open(&mut self) {
        self.active = true;
        self.query.clear();
        self.matches.clear();
    }

    /// Deactivates label-jump mode and clears the query and matches.
    pub fn close(&mut self) {
        self.active = false;
        self.query.clear();
        self.matches.clear();
    }

    /// Recomputes `matches` for `query` across lines `visible_start_line..=visible_end_line`.
    ///
    /// Clears `matches` when label-jump mode is inactive or `query` is empty.
    pub fn update_matches(&mut self, text: &str, visible_start_line: u32, visible_end_line: u32) {
        if !self.active || self.query.is_empty() {
            self.matches.clear();
            return;
        }
        self.matches =
            compute_flash_labels(text, visible_start_line, visible_end_line, &self.query);
    }

    /// Returns the labeled match assigned to `ch`, if any.
    #[must_use]
    pub fn match_for_label(&self, ch: char) -> Option<&FlashMatch> {
        self.matches.iter().find(|m| m.label == ch)
    }
}

/// Computes single-character jump labels for matches of `query` within the visible line range.
///
/// Behavior:
/// - **Smart-case**: case-insensitive when `query` contains no uppercase characters, and
///   case-sensitive as soon as `query` contains any uppercase character.
/// - **Viewport scoping**: scans only lines in `visible_start_line..=visible_end_line`, safely
///   clamped to document bounds (returns an empty vector if `query` is empty or the range is
///   inverted/out-of-bounds).
/// - **Collision avoidance**: skips label characters that immediately follow any match so typing
///   another search character never conflicts with triggering a jump label; falls back to the full
///   [`FLASH_LABELS`] pool if every label collides.
/// - **Exact coordinates**: populates 0-based `line`, UTF-16 `col_utf16`, and UTF-8
///   `byte_start..byte_end` offsets into `text`.
#[must_use]
pub fn compute_flash_labels(
    text: &str,
    visible_start_line: u32,
    visible_end_line: u32,
    query: &str,
) -> Vec<FlashMatch> {
    if query.is_empty() || text.is_empty() || visible_start_line > visible_end_line {
        return Vec::new();
    }

    let case_sensitive = query.chars().any(char::is_uppercase);
    let mut raw_matches: Vec<(u32, u32, usize, usize)> = Vec::new();
    let mut forbidden_labels: BTreeSet<char> = BTreeSet::new();

    let mut line_idx: u32 = 0;
    let mut offset: usize = 0;

    while offset < text.len() {
        if line_idx > visible_end_line {
            break;
        }
        let rest = &text[offset..];
        let (raw_len, next_offset) = match rest.find('\n') {
            Some(nl) => (nl, offset + nl + 1),
            None => (rest.len(), text.len()),
        };

        if line_idx >= visible_start_line {
            let line_content = rest[..raw_len]
                .strip_suffix('\r')
                .unwrap_or(&rest[..raw_len]);
            for (rel_start, rel_end) in find_line_matches(line_content, query, case_sensitive) {
                let col_utf16 = u32::try_from(line_content[..rel_start].encode_utf16().count())
                    .unwrap_or(u32::MAX);
                let byte_start = offset + rel_start;
                let byte_end = offset + rel_end;

                if let Some(next_ch) = line_content[rel_end..].chars().next() {
                    forbidden_labels.insert(next_ch);
                    for lower in next_ch.to_lowercase() {
                        forbidden_labels.insert(lower);
                    }
                }

                raw_matches.push((line_idx, col_utf16, byte_start, byte_end));
            }
        }

        offset = next_offset;
        let Some(next_line) = line_idx.checked_add(1) else {
            break;
        };
        line_idx = next_line;
    }

    if raw_matches.is_empty() {
        return Vec::new();
    }

    let mut available_labels: Vec<char> = FLASH_LABELS
        .iter()
        .copied()
        .filter(|ch| !forbidden_labels.contains(ch))
        .collect();

    if available_labels.is_empty() {
        available_labels.extend_from_slice(FLASH_LABELS);
    }

    raw_matches
        .into_iter()
        .zip(available_labels)
        .map(
            |((line, col_utf16, byte_start, byte_end), label)| FlashMatch {
                label,
                line,
                col_utf16,
                byte_start,
                byte_end,
            },
        )
        .collect()
}

/// Finds non-overlapping `(byte_start, byte_end)` matches of `query` within a single `line`.
fn find_line_matches(line: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if query.is_empty() || line.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return line
            .match_indices(query)
            .map(|(start, matched)| (start, start + matched.len()))
            .collect();
    }

    if line.is_ascii() && query.is_ascii() {
        let needle = query.as_bytes();
        let haystack = line.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + needle.len() <= haystack.len() {
            if haystack[i..i + needle.len()].eq_ignore_ascii_case(needle) {
                out.push((i, i + needle.len()));
                i += needle.len();
            } else {
                i += 1;
            }
        }
        return out;
    }

    let query_lower: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query_lower.is_empty() {
        return Vec::new();
    }

    let mut folded: Vec<(char, usize, usize)> = Vec::with_capacity(line.len());
    for (byte_start, ch) in line.char_indices() {
        let byte_end = byte_start + ch.len_utf8();
        for lower in ch.to_lowercase() {
            folded.push((lower, byte_start, byte_end));
        }
    }

    let qlen = query_lower.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i + qlen <= folded.len() {
        let is_char_start = i == 0 || folded[i].1 != folded[i - 1].1;
        let is_char_end = i + qlen == folded.len() || folded[i + qlen].1 != folded[i + qlen - 1].1;
        if is_char_start && is_char_end && (0..qlen).all(|k| folded[i + k].0 == query_lower[k]) {
            let match_start = folded[i].1;
            let match_end = folded[i + qlen - 1].2;
            out.push((match_start, match_end));
            i += qlen;
            while i < folded.len() && folded[i].1 < match_end {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn flash_labels_has_all_26_unique_home_row_first_letters() {
        assert_eq!(FLASH_LABELS.len(), 26);
        assert_eq!(
            &FLASH_LABELS[..9],
            &['a', 's', 'd', 'f', 'j', 'k', 'l', 'g', 'h']
        );
        let unique: BTreeSet<char> = FLASH_LABELS.iter().copied().collect();
        assert_eq!(unique.len(), 26);
        for ch in 'a'..='z' {
            assert!(unique.contains(&ch), "missing label `{ch}`");
        }
    }

    #[test]
    fn smart_case_matching_switches_on_uppercase_query() {
        let text = "Foo foo FOO bar";

        // All-lowercase query -> case-insensitive (3 matches).
        let insensitive = compute_flash_labels(text, 0, 0, "foo");
        assert_eq!(insensitive.len(), 3);
        assert_eq!(
            &text[insensitive[0].byte_start..insensitive[0].byte_end],
            "Foo"
        );
        assert_eq!(
            &text[insensitive[1].byte_start..insensitive[1].byte_end],
            "foo"
        );
        assert_eq!(
            &text[insensitive[2].byte_start..insensitive[2].byte_end],
            "FOO"
        );

        // Any uppercase char in query -> case-sensitive (1 match).
        let sensitive = compute_flash_labels(text, 0, 0, "Foo");
        assert_eq!(sensitive.len(), 1);
        assert_eq!(sensitive[0].byte_start, 0);
        assert_eq!(sensitive[0].byte_end, 3);
        assert_eq!(sensitive[0].col_utf16, 0);
    }

    #[test]
    fn viewport_scoping_and_bounds_clamping() {
        let text = "line0 foo\nline1 foo\r\nline2 foo\nline3 foo";

        // Only lines 1..=2 visible.
        let matches = compute_flash_labels(text, 1, 2, "foo");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].line, 1);
        assert_eq!(matches[0].col_utf16, 6);
        assert_eq!(&text[matches[0].byte_start..matches[0].byte_end], "foo");
        assert_eq!(matches[1].line, 2);
        assert_eq!(matches[1].col_utf16, 6);
        assert_eq!(&text[matches[1].byte_start..matches[1].byte_end], "foo");

        // Clamped end line beyond document bounds does not panic.
        let clamped = compute_flash_labels(text, 2, 999, "foo");
        assert_eq!(clamped.len(), 2);
        assert_eq!(clamped[0].line, 2);
        assert_eq!(clamped[1].line, 3);

        // Start past EOF or inverted range returns empty.
        assert!(compute_flash_labels(text, 50, 100, "foo").is_empty());
        assert!(compute_flash_labels(text, 3, 1, "foo").is_empty());
        assert!(compute_flash_labels(text, 0, 10, "").is_empty());
        assert!(compute_flash_labels("", 0, 10, "foo").is_empty());
    }

    #[test]
    fn collision_avoidance_skips_next_characters_and_falls_back_when_exhausted() {
        // Matches of "fn " are followed by 'a', 's', 'd', 'F' (folded to 'f').
        let text = "fn alpha() fn sigma() fn delta() fn Fox()";
        let matches = compute_flash_labels(text, 0, 0, "fn ");
        assert_eq!(matches.len(), 4);
        // 'a', 's', 'd', 'f' are all skipped; next home-row labels are 'j', 'k', 'l', 'g'.
        let labels: Vec<char> = matches.iter().map(|m| m.label).collect();
        assert_eq!(labels, vec!['j', 'k', 'l', 'g']);

        // Every lowercase letter a..=z immediately follows "x" -> all 26 collide -> graceful fallback.
        let mut all_collide = String::new();
        for ch in 'a'..='z' {
            all_collide.push('x');
            all_collide.push(ch);
            all_collide.push(' ');
        }
        let fallback = compute_flash_labels(&all_collide, 0, 0, "x");
        assert_eq!(fallback.len(), FLASH_LABELS.len());
        let fallback_labels: Vec<char> = fallback.iter().map(|m| m.label).collect();
        assert_eq!(fallback_labels, FLASH_LABELS);
    }

    #[test]
    fn utf16_columns_and_utf8_byte_ranges_with_unicode_and_emoji() {
        // '🚀' = 4 UTF-8 bytes, 2 UTF-16 code units; 'é' = 2 UTF-8 bytes, 1 UTF-16 code unit;
        // '中' = 3 UTF-8 bytes, 1 UTF-16 code unit.
        let text = "🚀 é中 Café\ncafé";
        let matches = compute_flash_labels(text, 0, 1, "café");
        assert_eq!(matches.len(), 2);

        // Line 0: "🚀 " (2+1=3) + "é中 " (1+1+1=3) => col_utf16 = 6.
        assert_eq!(matches[0].line, 0);
        assert_eq!(matches[0].col_utf16, 6);
        assert_eq!(&text[matches[0].byte_start..matches[0].byte_end], "Café");

        // Line 1: starts at col 0.
        assert_eq!(matches[1].line, 1);
        assert_eq!(matches[1].col_utf16, 0);
        assert_eq!(&text[matches[1].byte_start..matches[1].byte_end], "café");
    }

    #[test]
    fn flash_jump_state_lifecycle_and_lookup() {
        let doc = "alpha\nbeta\ngamma\nalpha two";
        let mut state = FlashJumpState::default();
        assert!(!state.active);
        assert!(state.matches.is_empty());

        // Inactive state ignores update_matches.
        state.query = "alpha".to_owned();
        state.update_matches(doc, 0, 10);
        assert!(state.matches.is_empty());

        // Open clears stale query and starts fresh.
        state.open();
        assert!(state.active);
        assert!(state.query.is_empty());

        state.query.push_str("alpha");
        state.update_matches(doc, 0, 10);
        assert_eq!(state.matches.len(), 2);

        let first_label = state.matches[0].label;
        let found = state
            .match_for_label(first_label)
            .expect("label must resolve");
        assert_eq!(found.line, 0);
        assert_eq!(found.byte_start, 0);
        assert_eq!(found.byte_end, 5);
        assert!(state.match_for_label('!').is_none());

        state.close();
        assert!(!state.active);
        assert!(state.query.is_empty());
        assert!(state.matches.is_empty());
    }
}
