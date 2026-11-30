//! Real-time document & selection word-count formatting built on `ecclesia_text::Rope`.

use ecclesia_text::{Rope, WordSummary};

/// Snapshot of document metrics displayed in the Status Bar and Document Summary Popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentMetrics {
    /// Total words in document.
    pub words: usize,
    /// Total characters (including whitespace).
    pub chars: usize,
    /// Total non-whitespace characters.
    pub chars_no_ws: usize,
    /// Extended Unicode grapheme count.
    pub graphemes: usize,
    /// Total line count.
    pub lines: usize,
    /// Paragraph count.
    pub paragraphs: usize,
    /// CJK ideograph count.
    pub cjk_ideographs: usize,
    /// Estimated reading time in seconds (at 225 WPM).
    pub reading_time_secs: usize,
    /// Estimated speaking time in seconds (at 130 WPM).
    pub speaking_time_secs: usize,
    /// Optional active selection word/char stats.
    pub selection: Option<WordSummary>,
}

impl DocumentMetrics {
    /// Computes instant O(1) document metrics directly from `rope`'s cached root monoid.
    #[must_use]
    pub fn from_rope(rope: &Rope, selection_bytes: Option<std::ops::Range<usize>>) -> Self {
        let summary = rope.summary();
        let ws = summary.word_stats;
        let selection = selection_bytes.and_then(|r| {
            let start = rope.floor_char_boundary(r.start);
            let end = rope.floor_char_boundary(r.end);
            (start < end).then(|| rope.summary_for_range(start..end).word_stats)
        });

        Self {
            words: ws.words,
            chars: summary.chars,
            chars_no_ws: ws.chars_no_ws,
            graphemes: ws.graphemes,
            lines: rope.len_lines(),
            paragraphs: ws.paragraphs,
            cjk_ideographs: ws.cjk_ideographs,
            reading_time_secs: ws.reading_time_secs(225),
            speaking_time_secs: ws.reading_time_secs(130),
            selection,
        }
    }

    /// Formats the compact status bar pill label (e.g. `"1,428 words"` or `"Sel: 12w / 1,428w"`).
    #[must_use]
    pub fn status_label(&self) -> String {
        if let Some(sel) = self.selection {
            format!("Sel: {}w · {} words", sel.words, self.words)
        } else if self.words == 1 {
            "1 word".to_owned()
        } else {
            format!("{} words", self.words)
        }
    }

    /// Formats estimated reading time cleanly (e.g., `"< 1 min"`, `"4 min"`).
    #[must_use]
    pub fn reading_time_label(&self) -> String {
        if self.reading_time_secs == 0 {
            "0 min".to_owned()
        } else if self.reading_time_secs < 60 {
            "< 1 min".to_owned()
        } else {
            format!("{} min", self.reading_time_secs.div_ceil(60))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_clamps_non_char_boundary_and_oob_ranges() {
        let rope = Rope::from_text("hello 🚀 世界 world");
        let rocket_pos = "hello ".len();
        // Both endpoints inside multibyte chars and past EOF must never panic.
        let metrics = DocumentMetrics::from_rope(&rope, Some((rocket_pos + 1)..999));
        assert!(metrics.selection.is_some());
        assert!(metrics.selection.expect("non-empty selection").words >= 2);

        // Selection strictly within a single multibyte char floors both ends to the same offset.
        let collapsed = DocumentMetrics::from_rope(&rope, Some((rocket_pos + 1)..(rocket_pos + 3)));
        assert!(collapsed.selection.is_none());

        // Inverted range returns None safely.
        #[allow(clippy::reversed_empty_ranges)]
        let inverted = DocumentMetrics::from_rope(&rope, Some(10..2));
        assert!(inverted.selection.is_none());
    }
}
