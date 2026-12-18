//! Notepad++ 5-color independent style tokens and line bookmarks.
//!
//! [`StyleTokenManager`] maintains five independent highlight slots (`One`–`Five`)
//! that can each track a distinct token/pattern simultaneously, jump between
//! occurrences, and extract matched text. [`BookmarkSet`] tracks 0-based bookmarked
//! line numbers with wrapping navigation and inverse bulk line actions.

use std::collections::BTreeSet;
use std::collections::btree_set::Iter as BTreeSetIter;

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::find_replace::{CaseSensitivity, WordBoundary};
use crate::line_ops::{LineOpError, rejoin_lines, split_lines_meta};

/// One of five independent Notepad++ highlight color slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StyleSlot {
    /// Style token slot 1.
    One,
    /// Style token slot 2.
    Two,
    /// Style token slot 3.
    Three,
    /// Style token slot 4.
    Four,
    /// Style token slot 5.
    Five,
}

impl StyleSlot {
    /// All five slots in canonical order.
    pub const ALL: [Self; 5] = [Self::One, Self::Two, Self::Three, Self::Four, Self::Five];

    /// Zero-based array index (`0..=4`) for this slot.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Three => 2,
            Self::Four => 3,
            Self::Five => 4,
        }
    }
}

/// Active pattern rule stored in a single [`StyleSlot`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StyleTokenRule {
    /// Literal token or text pattern being highlighted.
    pub query: String,
    /// Case sensitivity of the highlight rule.
    pub case_sensitivity: CaseSensitivity,
    /// Whether matches must sit on word boundaries.
    pub word_boundary: WordBoundary,
}

/// Highlight span produced by [`StyleTokenManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StyleTokenSpan {
    /// Slot whose rule produced this span.
    pub slot: StyleSlot,
    /// Inclusive starting byte offset within the document text.
    pub start: usize,
    /// Exclusive ending byte offset within the document text.
    pub end: usize,
}

/// Manages up to five simultaneous independent style-token highlight rules and single-span marks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleTokenManager {
    slots: [Option<StyleTokenRule>; 5],
    /// Exact single-occurrence byte ranges highlighted via "Style one token" (`(start, end)`).
    #[serde(default)]
    single_spans: [Vec<(usize, usize)>; 5],
}

impl StyleTokenManager {
    /// Creates an empty manager with all five style slots cleared.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Assigns a highlight pattern to `slot`.
    ///
    /// Passing an empty `query` clears `slot`.
    pub fn mark_slot(
        &mut self,
        slot: StyleSlot,
        query: impl Into<String>,
        case_sensitivity: CaseSensitivity,
        word_boundary: WordBoundary,
    ) {
        let query = query.into();
        if query.is_empty() {
            self.slots[slot.index()] = None;
        } else {
            self.slots[slot.index()] = Some(StyleTokenRule {
                query,
                case_sensitivity,
                word_boundary,
            });
        }
    }

    /// Highlights a single exact byte span `(start, end)` in `slot` ("Style one token").
    pub fn mark_single_span(&mut self, slot: StyleSlot, start: usize, end: usize) {
        if end <= start {
            return;
        }
        let spans = &mut self.single_spans[slot.index()];
        if !spans.contains(&(start, end)) {
            spans.push((start, end));
            spans.sort_unstable();
        }
    }

    /// Returns the active rule in `slot`, if any.
    #[must_use]
    pub fn slot_rule(&self, slot: StyleSlot) -> Option<&StyleTokenRule> {
        self.slots[slot.index()].as_ref()
    }

    /// Clears a single highlight slot (both all-occurrence rules and single-token spans).
    pub fn clear_slot(&mut self, slot: StyleSlot) {
        self.slots[slot.index()] = None;
        self.single_spans[slot.index()].clear();
    }

    /// Clears all five highlight slots.
    pub fn clear_all(&mut self) {
        self.slots = [None, None, None, None, None];
        self.single_spans = Default::default();
    }

    /// Returns the number of currently active highlight slots (`0..=5`).
    #[must_use]
    pub fn active_slot_count(&self) -> usize {
        (0..5)
            .filter(|&i| self.slots[i].is_some() || !self.single_spans[i].is_empty())
            .count()
    }

    /// Finds all byte spans in `text` matching the rule or single-token spans in `slot`.
    #[must_use]
    pub fn find_slot_ranges(&self, text: &str, slot: StyleSlot) -> Vec<StyleTokenSpan> {
        let mut out = Vec::new();
        if let Some(rule) = self.slot_rule(slot)
            && let Some(re) = compile_rule_regex(rule)
        {
            out.extend(re.find_iter(text).map(|m| StyleTokenSpan {
                slot,
                start: m.start(),
                end: m.end(),
            }));
        }
        let len = text.len();
        for &(start, end) in &self.single_spans[slot.index()] {
            if start < end
                && end <= len
                && text.is_char_boundary(start)
                && text.is_char_boundary(end)
                && !out.iter().any(|s| s.start == start && s.end == end)
            {
                out.push(StyleTokenSpan { slot, start, end });
            }
        }
        out.sort_by_key(|s| (s.start, s.end));
        out
    }

    /// Finds all spans across all five active slots, sorted by `(start, slot)`.
    #[must_use]
    pub fn find_all_ranges(&self, text: &str) -> Vec<StyleTokenSpan> {
        let mut spans = Vec::new();
        for slot in StyleSlot::ALL {
            spans.extend(self.find_slot_ranges(text, slot));
        }
        spans.sort_by_key(|s| (s.start, s.slot));
        spans
    }

    /// Jumps to the next occurrence for `slot` strictly after `cursor_byte`, wrapping to the first.
    #[must_use]
    pub fn next_occurrence(
        &self,
        text: &str,
        slot: StyleSlot,
        cursor_byte: usize,
    ) -> Option<StyleTokenSpan> {
        let spans = self.find_slot_ranges(text, slot);
        if spans.is_empty() {
            return None;
        }
        spans
            .iter()
            .copied()
            .find(|s| s.start > cursor_byte)
            .or_else(|| spans.first().copied())
    }

    /// Jumps to the previous occurrence for `slot` strictly before `cursor_byte`, wrapping to the last.
    #[must_use]
    pub fn prev_occurrence(
        &self,
        text: &str,
        slot: StyleSlot,
        cursor_byte: usize,
    ) -> Option<StyleTokenSpan> {
        let spans = self.find_slot_ranges(text, slot);
        if spans.is_empty() {
            return None;
        }
        spans
            .iter()
            .copied()
            .rev()
            .find(|s| s.start < cursor_byte)
            .or_else(|| spans.last().copied())
    }

    /// Extracts all styled token substrings from `text` for a specific slot or across all slots.
    #[must_use]
    pub fn extract_styled_tokens<'a>(
        &self,
        text: &'a str,
        slot: Option<StyleSlot>,
    ) -> Vec<&'a str> {
        let spans = match slot {
            Some(specific) => self.find_slot_ranges(text, specific),
            None => self.find_all_ranges(text),
        };
        spans
            .into_iter()
            .filter_map(|span| text.get(span.start..span.end))
            .collect()
    }
}

fn compile_rule_regex(rule: &StyleTokenRule) -> Option<Regex> {
    let escaped = regex::escape(&rule.query);
    let pattern = match rule.word_boundary {
        WordBoundary::Any => escaped,
        WordBoundary::WholeWord => format!(r"\b(?:{escaped})\b"),
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(rule.case_sensitivity == CaseSensitivity::Insensitive)
        .build()
        .ok()
}

/// Ordered set of 0-based bookmarked line indices supporting bulk line operations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkSet {
    lines: BTreeSet<usize>,
}

impl BookmarkSet {
    /// Creates an empty bookmark set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggles the bookmark on 0-based `line`, returning `true` if now bookmarked.
    pub fn toggle(&mut self, line: usize) -> bool {
        if self.lines.remove(&line) {
            false
        } else {
            self.lines.insert(line);
            true
        }
    }

    /// Adds a bookmark on 0-based `line`, returning `true` if it was newly inserted.
    pub fn add(&mut self, line: usize) -> bool {
        self.lines.insert(line)
    }

    /// Removes the bookmark on 0-based `line`, returning `true` if it was present.
    pub fn remove(&mut self, line: usize) -> bool {
        self.lines.remove(&line)
    }

    /// Returns `true` if 0-based `line` is bookmarked.
    #[must_use]
    pub fn contains(&self, line: usize) -> bool {
        self.lines.contains(&line)
    }

    /// Returns the number of bookmarked lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Returns `true` if no lines are bookmarked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Removes all bookmarks.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Iterates over bookmarked 0-based line numbers in ascending order.
    pub fn iter(&self) -> BTreeSetIter<'_, usize> {
        self.lines.iter()
    }

    /// Returns the next bookmarked line strictly after `current_line`, wrapping to the first.
    #[must_use]
    pub fn next(&self, current_line: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        self.lines
            .range((
                std::ops::Bound::Excluded(current_line),
                std::ops::Bound::Unbounded,
            ))
            .next()
            .copied()
            .or_else(|| self.lines.first().copied())
    }

    /// Returns the previous bookmarked line strictly before `current_line`, wrapping to the last.
    #[must_use]
    pub fn prev(&self, current_line: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        self.lines
            .range(..current_line)
            .next_back()
            .copied()
            .or_else(|| self.lines.last().copied())
    }

    /// Bookmarks every 0-based line in `text` matching `pattern`, returning the count of matched lines.
    ///
    /// # Errors
    ///
    /// Returns [`LineOpError`] if `pattern` is not a valid regular expression.
    pub fn mark_regex_lines(&mut self, text: &str, pattern: &str) -> Result<usize, LineOpError> {
        let re = Regex::new(pattern)?;
        let (lines, _, _) = split_lines_meta(text);
        let mut matched = 0usize;
        for (idx, line) in lines.into_iter().enumerate() {
            if re.is_match(line) {
                self.lines.insert(idx);
                matched += 1;
            }
        }
        Ok(matched)
    }

    /// Copies only the bookmarked lines from `text`, preserving EOL style.
    #[must_use]
    pub fn copy_bookmarked(&self, text: &str) -> String {
        let (lines, eol, trailing) = split_lines_meta(text);
        let kept: Vec<&str> = lines
            .into_iter()
            .enumerate()
            .filter_map(|(idx, line)| self.lines.contains(&idx).then_some(line))
            .collect();
        rejoin_lines(&kept, eol, trailing)
    }

    /// Deletes all bookmarked lines from `text`, preserving EOL style.
    #[must_use]
    pub fn delete_bookmarked(&self, text: &str) -> String {
        let (lines, eol, trailing) = split_lines_meta(text);
        let kept: Vec<&str> = lines
            .into_iter()
            .enumerate()
            .filter_map(|(idx, line)| (!self.lines.contains(&idx)).then_some(line))
            .collect();
        rejoin_lines(&kept, eol, trailing)
    }

    /// Deletes all unmarked lines from `text` (retaining only bookmarked lines).
    #[must_use]
    pub fn delete_unmarked(&self, text: &str) -> String {
        self.copy_bookmarked(text)
    }

    /// Inverts bookmarks across `0..total_lines` (marked becomes unmarked and vice versa).
    pub fn inverse_bookmarks(&mut self, total_lines: usize) {
        let mut inverted = BTreeSet::new();
        for idx in 0..total_lines {
            if !self.lines.contains(&idx) {
                inverted.insert(idx);
            }
        }
        self.lines = inverted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_one_token_marks_only_the_exact_byte_span_and_clears_cleanly() {
        let text = "alpha beta alpha gamma alpha";
        let mut mgr = StyleTokenManager::new();
        // Style only the second "alpha" at bytes 11..16
        mgr.mark_single_span(StyleSlot::Two, 11, 16);
        assert_eq!(mgr.active_slot_count(), 1);
        let spans = mgr.find_slot_ranges(text, StyleSlot::Two);
        assert_eq!(spans.len(), 1);
        assert_eq!(&text[spans[0].start..spans[0].end], "alpha");
        assert_eq!(spans[0].start, 11);
        assert_eq!(spans[0].end, 16);

        // Clearing another slot leaves slot Two intact; clearing Two removes it.
        mgr.clear_slot(StyleSlot::One);
        assert_eq!(mgr.active_slot_count(), 1);
        mgr.clear_slot(StyleSlot::Two);
        assert_eq!(mgr.active_slot_count(), 0);
        assert!(mgr.find_slot_ranges(text, StyleSlot::Two).is_empty());
    }
}
