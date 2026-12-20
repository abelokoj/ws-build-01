//! Clean-room Copy-on-Write B+ `SumTree` Rope (`ecclesia-text` Tier A, `T4`).
//!
//! Designed for sub-millisecond editing, O(1) immutable snapshots (`Arc` clone ~10ns), and O(log N)
//! coordinate conversions across bytes, Unicode chars, UTF-16 code units (for LSP), lines,
//! longest line length, and **real-time incremental word / character / grapheme / paragraph counts**.

use std::ops::Range;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

/// Target maximum leaf chunk size in bytes (~1.5 KB for cache-friendly localized edits).
const MAX_LEAF_BYTES: usize = 1536;
/// Target split threshold for internal B+ tree nodes.
const MAX_CHILDREN: usize = 16;

/// Boundary character class used to stitch split words and paragraphs across adjacent leaves in O(1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeClass {
    /// Empty subtree.
    #[default]
    Empty,
    /// Alphanumeric / Latin / Unicode word character (participates in word stitching).
    WordChar,
    /// CJK ideograph (each ideograph counts as 1 word in Academic/MS-Word mode; does not merge).
    CjkChar,
    /// Non-newline whitespace or punctuation separating words.
    Separator,
    /// Ends/starts with a single newline (`\n`).
    SingleNewline,
    /// Ends/starts with a blank line (`\n\n` or whitespace-only line break).
    BlankLine,
}

/// Associative real-time word-count monoid stored in every `SumTree` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WordSummary {
    /// Total words (Unicode word runs + individual CJK ideographs).
    pub words: usize,
    /// Non-whitespace Unicode scalar values.
    pub chars_no_ws: usize,
    /// Extended grapheme clusters (UAX #29).
    pub graphemes: usize,
    /// Lines containing at least one non-whitespace character.
    pub non_empty_lines: usize,
    /// Contiguous blocks of non-blank lines.
    pub paragraphs: usize,
    /// CJK unified ideograph count.
    pub cjk_ideographs: usize,
    /// Leftmost character/line boundary class of this chunk.
    pub left_edge: EdgeClass,
    /// Rightmost character/line boundary class of this chunk.
    pub right_edge: EdgeClass,
    /// Whether the first line of this chunk contains any non-whitespace char.
    pub first_line_non_empty: bool,
    /// Whether the second line of this chunk (if any) contains any non-whitespace char.
    pub second_line_non_empty: bool,
    /// Whether the second-to-last line of this chunk (if any) contains any non-whitespace char.
    pub prev_last_line_non_empty: bool,
    /// Whether the last line of this chunk contains any non-whitespace char.
    pub last_line_non_empty: bool,
    /// Whether this chunk contains any newline (`\n`).
    pub has_newline: bool,
    /// Number of `\n` characters in this chunk, capped at `2` (`0`, `1`, or `2+`).
    pub newline_count_capped: u8,
}

impl WordSummary {
    /// Computes the exact [`WordSummary`] for a single UTF-8 leaf string.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        if text.is_empty() {
            return Self::default();
        }

        let mut words = 0_usize;
        let mut chars_no_ws = 0_usize;
        let mut cjk_ideographs = 0_usize;
        let mut in_word = false;

        let mut first_char: Option<char> = None;
        let mut last_char: Option<char> = None;

        for ch in text.chars() {
            if first_char.is_none() {
                first_char = Some(ch);
            }
            last_char = Some(ch);

            if !ch.is_whitespace() {
                chars_no_ws += 1;
            }

            if is_cjk_ideograph(ch) {
                cjk_ideographs += 1;
                words += 1;
                in_word = false;
            } else if is_word_char(ch) {
                if !in_word {
                    words += 1;
                    in_word = true;
                }
            } else {
                in_word = false;
            }
        }

        let graphemes = text.graphemes(true).count();

        let mut non_empty_lines = 0_usize;
        let mut paragraphs = 0_usize;
        let mut in_para = false;
        let mut first_line_non_empty = false;
        let mut second_line_non_empty = false;
        let mut prev_last_line_non_empty = false;
        let mut last_line_non_empty = false;
        let mut newline_count_capped = 0_u8;

        for (idx, line) in text.split('\n').enumerate() {
            let non_empty = line.chars().any(|c| !c.is_whitespace());
            if idx == 0 {
                first_line_non_empty = non_empty;
            } else {
                newline_count_capped = newline_count_capped.saturating_add(1).min(2);
                if idx == 1 {
                    second_line_non_empty = non_empty;
                }
                prev_last_line_non_empty = last_line_non_empty;
            }
            last_line_non_empty = non_empty;
            if non_empty {
                non_empty_lines += 1;
                if !in_para {
                    paragraphs += 1;
                    in_para = true;
                }
            } else {
                in_para = false;
            }
        }

        let has_newline = newline_count_capped > 0;
        let left_edge = classify_edge(first_char, text.starts_with("\n\n"));
        let right_edge = classify_edge(last_char, text.ends_with("\n\n"));

        Self {
            words,
            chars_no_ws,
            graphemes,
            non_empty_lines,
            paragraphs,
            cjk_ideographs,
            left_edge,
            right_edge,
            first_line_non_empty,
            second_line_non_empty,
            prev_last_line_non_empty,
            last_line_non_empty,
            has_newline,
            newline_count_capped,
        }
    }

    /// Associatively merges two adjacent [`WordSummary`] values in O(1).
    #[must_use]
    pub fn combine(left: Self, right: Self) -> Self {
        if left.left_edge == EdgeClass::Empty {
            return right;
        }
        if right.left_edge == EdgeClass::Empty {
            return left;
        }

        let word_join = usize::from(
            left.right_edge == EdgeClass::WordChar && right.left_edge == EdgeClass::WordChar,
        );

        // When a single line spans the chunk boundary (no `\n` between left's last line and right's first line),
        // both chunks counted that line if both halves had non-whitespace characters.
        let line_join = usize::from(left.last_line_non_empty && right.first_line_non_empty);

        // Exact monoid transition across the merged seam line `M = left.last || right.first`:
        // - Both halves non-empty -> same line merges two runs into one.
        // - Left ends with an empty trailing line after a non-empty line (`prev_last == true`) and
        //   right starts non-empty -> the trailing line becomes non-empty and bridges both paragraphs.
        // - Left ends non-empty and right starts with an empty leading line followed by a non-empty
        //   second line (`second == true`) -> the leading line becomes non-empty and bridges both paragraphs.
        let para_join = usize::from(
            (left.last_line_non_empty && right.first_line_non_empty)
                || (!left.last_line_non_empty
                    && right.first_line_non_empty
                    && left.prev_last_line_non_empty)
                || (left.last_line_non_empty
                    && !right.first_line_non_empty
                    && right.second_line_non_empty),
        );

        let merged_mid = left.last_line_non_empty || right.first_line_non_empty;

        let first_line_non_empty = if left.newline_count_capped == 0 {
            merged_mid
        } else {
            left.first_line_non_empty
        };
        let second_line_non_empty = match left.newline_count_capped {
            0 => right.second_line_non_empty,
            1 => merged_mid,
            _ => left.second_line_non_empty,
        };
        let last_line_non_empty = if right.newline_count_capped == 0 {
            merged_mid
        } else {
            right.last_line_non_empty
        };
        let prev_last_line_non_empty = match right.newline_count_capped {
            0 => left.prev_last_line_non_empty,
            1 => merged_mid,
            _ => right.prev_last_line_non_empty,
        };
        let newline_count_capped = left
            .newline_count_capped
            .saturating_add(right.newline_count_capped)
            .min(2);

        Self {
            words: left.words + right.words - word_join,
            chars_no_ws: left.chars_no_ws + right.chars_no_ws,
            graphemes: left.graphemes + right.graphemes,
            non_empty_lines: left.non_empty_lines + right.non_empty_lines - line_join,
            paragraphs: left.paragraphs + right.paragraphs - para_join,
            cjk_ideographs: left.cjk_ideographs + right.cjk_ideographs,
            left_edge: left.left_edge,
            right_edge: right.right_edge,
            first_line_non_empty,
            second_line_non_empty,
            prev_last_line_non_empty,
            last_line_non_empty,
            has_newline: newline_count_capped > 0,
            newline_count_capped,
        }
    }

    /// Estimated reading time in seconds at `words_per_minute` (typically `225`).
    #[must_use]
    pub fn reading_time_secs(&self, words_per_minute: usize) -> usize {
        if self.words == 0 || words_per_minute == 0 {
            return 0;
        }
        (self.words * 60).div_ceil(words_per_minute)
    }
}

/// Composite summary monoid stored in every `SumTree` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextSummary {
    /// UTF-8 byte length.
    pub bytes: usize,
    /// Unicode scalar (`char`) count.
    pub chars: usize,
    /// UTF-16 code units (for O(log N) LSP position mapping).
    pub utf16_units: usize,
    /// Number of `\n` line breaks.
    pub lines: usize,
    /// Character length of the first line segment in this subtree.
    pub first_line_chars: usize,
    /// Character length of the last line segment in this subtree.
    pub last_line_chars: usize,
    /// Longest single line length (in chars) within this subtree.
    pub longest_line_chars: usize,
    /// Whether this subtree contains `\r\n`.
    pub has_crlf: bool,
    /// Whether this subtree ends with `\r` (for associative CRLF detection across leaf splits).
    pub ends_with_cr: bool,
    /// Whether this subtree starts with `\n` (for associative CRLF detection across leaf splits).
    pub starts_with_lf: bool,
    /// Whether this subtree contains any non-ASCII byte (`>= 0x80`).
    pub has_non_ascii: bool,
    /// Real-time incremental word-count metrics.
    pub word_stats: WordSummary,
}

impl TextSummary {
    /// Summarizes a leaf string slice.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        let bytes = text.len();
        let mut chars = 0_usize;
        let mut utf16_units = 0_usize;
        let mut lines = 0_usize;
        let mut first_line_chars = 0_usize;
        let mut cur_line_chars = 0_usize;
        let mut longest_line_chars = 0_usize;
        let has_crlf = text.contains("\r\n");
        let ends_with_cr = text.ends_with('\r');
        let starts_with_lf = text.starts_with('\n');
        let has_non_ascii = !text.is_ascii();

        for ch in text.chars() {
            chars += 1;
            utf16_units += ch.len_utf16();
            if ch == '\n' {
                if lines == 0 {
                    first_line_chars = cur_line_chars;
                }
                longest_line_chars = longest_line_chars.max(cur_line_chars);
                cur_line_chars = 0;
                lines += 1;
            } else {
                cur_line_chars += 1;
            }
        }
        if lines == 0 {
            first_line_chars = cur_line_chars;
        }
        longest_line_chars = longest_line_chars.max(cur_line_chars);

        Self {
            bytes,
            chars,
            utf16_units,
            lines,
            first_line_chars,
            last_line_chars: cur_line_chars,
            longest_line_chars,
            has_crlf,
            ends_with_cr,
            starts_with_lf,
            has_non_ascii,
            word_stats: WordSummary::from_text(text),
        }
    }

    /// Associatively combines two adjacent [`TextSummary`] values.
    #[must_use]
    pub fn combine(left: Self, right: Self) -> Self {
        if left.bytes == 0 {
            return right;
        }
        if right.bytes == 0 {
            return left;
        }
        let joined_line = left.last_line_chars + right.first_line_chars;
        let first_line_chars = if left.lines == 0 {
            joined_line
        } else {
            left.first_line_chars
        };
        let last_line_chars = if right.lines == 0 {
            joined_line
        } else {
            right.last_line_chars
        };
        let longest_line_chars = left
            .longest_line_chars
            .max(right.longest_line_chars)
            .max(joined_line);

        Self {
            bytes: left.bytes + right.bytes,
            chars: left.chars + right.chars,
            utf16_units: left.utf16_units + right.utf16_units,
            lines: left.lines + right.lines,
            first_line_chars,
            last_line_chars,
            longest_line_chars,
            has_crlf: left.has_crlf
                || right.has_crlf
                || (left.ends_with_cr && right.starts_with_lf),
            ends_with_cr: right.ends_with_cr,
            starts_with_lf: left.starts_with_lf,
            has_non_ascii: left.has_non_ascii || right.has_non_ascii,
            word_stats: WordSummary::combine(left.word_stats, right.word_stats),
        }
    }
}

/// 0-based line and UTF-16 column coordinate (matching LSP `Position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Utf16Pos {
    /// 0-based line index.
    pub line: usize,
    /// 0-based UTF-16 code unit offset from line start.
    pub col_utf16: usize,
}

#[derive(Debug, Clone)]
enum Node {
    Leaf {
        text: String,
        summary: TextSummary,
    },
    Internal {
        height: u8,
        summary: TextSummary,
        children: Vec<Arc<Node>>,
    },
}

impl Node {
    fn summary(&self) -> TextSummary {
        match self {
            Self::Leaf { summary, .. } | Self::Internal { summary, .. } => *summary,
        }
    }

    fn height(&self) -> u8 {
        match self {
            Self::Leaf { .. } => 0,
            Self::Internal { height, .. } => *height,
        }
    }

    fn leaf(text: String) -> Arc<Self> {
        let summary = TextSummary::from_text(&text);
        Arc::new(Self::Leaf { text, summary })
    }

    fn internal(children: Vec<Arc<Self>>) -> Arc<Self> {
        debug_assert!(!children.is_empty());
        let height = children[0].height() + 1;
        let mut summary = TextSummary::default();
        for child in &children {
            summary = TextSummary::combine(summary, child.summary());
        }
        Arc::new(Self::Internal {
            height,
            summary,
            children,
        })
    }
}

/// Persistent Copy-on-Write B+ `SumTree` Rope.
///
/// Cloning a `Rope` is O(1) (`Arc` refcount increment) so background parsers, indexers, and
/// autosave workers can read snapshots concurrently without locks.
#[derive(Debug, Clone)]
pub struct Rope {
    root: Option<Arc<Node>>,
}

impl PartialEq for Rope {
    fn eq(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (None, None) => true,
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) => true,
            (Some(a), Some(b)) => {
                let sa = a.summary();
                let sb = b.summary();
                sa.bytes == sb.bytes
                    && sa.chars == sb.chars
                    && sa.lines == sb.lines
                    && self.to_string_owned() == other.to_string_owned()
            }
            _ => false,
        }
    }
}

impl Eq for Rope {}

impl Default for Rope {
    fn default() -> Self {
        Self::new()
    }
}

impl Rope {
    /// Creates an empty [`Rope`].
    #[must_use]
    pub const fn new() -> Self {
        Self { root: None }
    }

    /// Builds a balanced [`Rope`] from a UTF-8 string slice.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        if text.is_empty() {
            return Self::new();
        }
        let mut leaves = Vec::with_capacity(text.len() / MAX_LEAF_BYTES + 1);
        let mut offset = 0;
        while offset < text.len() {
            let end = floor_char_boundary(text, (offset + MAX_LEAF_BYTES).min(text.len()));
            leaves.push(Node::leaf(text[offset..end].to_owned()));
            offset = end;
        }
        Self {
            root: Some(build_tree_from_level(leaves)),
        }
    }

    /// Returns a lock-free O(1) immutable snapshot of this rope.
    #[must_use]
    pub fn snapshot(&self) -> Self {
        self.clone()
    }

    /// Returns the root [`TextSummary`] in O(1).
    #[must_use]
    pub fn summary(&self) -> TextSummary {
        self.root
            .as_ref()
            .map_or_else(TextSummary::default, |n| n.summary())
    }

    /// Returns the live O(1) [`WordSummary`] for the entire document.
    #[must_use]
    pub fn word_stats(&self) -> WordSummary {
        self.summary().word_stats
    }

    /// Total UTF-8 byte length.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.summary().bytes
    }

    /// Total Unicode scalar (`char`) count.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.summary().chars
    }

    /// Total line count (always `>= 1`, matching editor line numbering).
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.summary().lines + 1
    }

    /// Returns `true` if the rope contains zero bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len_bytes() == 0
    }

    /// Inserts `text` at UTF-8 byte offset `at` (panics if `at` is out of bounds or not a char boundary).
    pub fn insert(&mut self, at: usize, text: &str) {
        self.replace(at..at, text);
    }

    /// Deletes the UTF-8 byte range `range`.
    pub fn delete(&mut self, range: Range<usize>) {
        self.replace(range, "");
    }

    /// Replaces the UTF-8 byte range `range` with `replacement` in O(log N).
    pub fn replace(&mut self, range: Range<usize>, replacement: &str) {
        assert!(
            range.start <= range.end && range.end <= self.len_bytes(),
            "replace range {range:?} out of bounds for len {}",
            self.len_bytes()
        );
        let (prefix, rest) = split_opt(self.root.take(), range.start);
        let (_removed, suffix) = split_opt(rest, range.end - range.start);
        let mid = Self::from_text(replacement).root;
        let combined = concat_opt(concat_opt(prefix, mid), suffix);
        self.root = combined;
    }

    /// Returns a freshly allocated `String` of the entire rope.
    #[must_use]
    pub fn to_string_owned(&self) -> String {
        let mut out = String::with_capacity(self.len_bytes());
        if let Some(root) = &self.root {
            collect_str(root, &mut out);
        }
        out
    }

    /// Extracts the UTF-8 slice for `range` in O(log N + range.len()).
    #[must_use]
    pub fn slice(&self, range: Range<usize>) -> String {
        assert!(
            range.start <= range.end && range.end <= self.len_bytes(),
            "slice range {range:?} out of bounds for len {}",
            self.len_bytes()
        );
        if range.is_empty() {
            return String::new();
        }
        let mut out = String::with_capacity(range.len());
        if let Some(root) = &self.root {
            collect_slice(root, 0, &range, &mut out);
        }
        out
    }

    /// Computes the exact [`TextSummary`] (including exact selection word count) for `range` in O(log N).
    #[must_use]
    pub fn summary_for_range(&self, range: Range<usize>) -> TextSummary {
        assert!(
            range.start <= range.end && range.end <= self.len_bytes(),
            "summary range {range:?} out of bounds for len {}",
            self.len_bytes()
        );
        if range.is_empty() {
            return TextSummary::default();
        }
        match &self.root {
            Some(root) => summary_slice(root, 0, &range),
            None => TextSummary::default(),
        }
    }

    /// Maps a 0-based `line` index to its starting UTF-8 byte offset in O(log N).
    #[must_use]
    pub fn line_to_byte(&self, line: usize) -> usize {
        if line == 0 || self.root.is_none() {
            return 0;
        }
        if line > self.summary().lines {
            return self.len_bytes();
        }
        let root = self.root.as_ref().expect("checked non-empty");
        line_to_byte_node(root, line)
    }

    /// Maps a UTF-8 byte offset to its 0-based line index in O(log N).
    #[must_use]
    pub fn byte_to_line(&self, byte_offset: usize) -> usize {
        let clamped = byte_offset.min(self.len_bytes());
        let Some(root) = &self.root else {
            return 0;
        };
        byte_to_line_node(root, clamped)
    }

    /// Clamps `byte_offset` down to the nearest valid UTF-8 character boundary (`<= self.len_bytes()`).
    #[must_use]
    pub fn floor_char_boundary(&self, byte_offset: usize) -> usize {
        let clamped = byte_offset.min(self.len_bytes());
        let Some(root) = &self.root else {
            return 0;
        };
        floor_char_boundary_node(root, clamped)
    }

    /// Converts a UTF-8 byte offset to a 0-based `(line, utf16_col)` LSP coordinate in O(log N).
    #[must_use]
    pub fn byte_to_utf16_pos(&self, byte_offset: usize) -> Utf16Pos {
        let clamped = self.floor_char_boundary(byte_offset);
        let line = self.byte_to_line(clamped);
        let line_start = self.line_to_byte(line);
        let col_utf16 = self.summary_for_range(line_start..clamped).utf16_units;
        Utf16Pos { line, col_utf16 }
    }

    /// Converts a 0-based `(line, utf16_col)` LSP coordinate to a clamped UTF-8 byte offset.
    #[must_use]
    pub fn utf16_pos_to_byte(&self, pos: Utf16Pos) -> usize {
        let line_start = self.line_to_byte(pos.line);
        let next_line_start = if pos.line + 1 < self.len_lines() {
            self.line_to_byte(pos.line + 1)
        } else {
            self.len_bytes()
        };
        let line_text = self.slice(line_start..next_line_start);
        let trimmed = line_text
            .strip_suffix("\r\n")
            .or_else(|| line_text.strip_suffix('\n'))
            .unwrap_or(&line_text);
        let mut utf16 = 0_usize;
        let mut byte_in_line = 0_usize;
        for ch in trimmed.chars() {
            if utf16 >= pos.col_utf16 {
                break;
            }
            utf16 += ch.len_utf16();
            byte_in_line += ch.len_utf8();
        }
        line_start + byte_in_line
    }
}

fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B820..=0x2CEAF
            | 0x3040..=0x309F
            | 0x30A0..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn classify_edge(ch: Option<char>, is_blank_line: bool) -> EdgeClass {
    if is_blank_line {
        return EdgeClass::BlankLine;
    }
    match ch {
        None => EdgeClass::Empty,
        Some('\n') => EdgeClass::SingleNewline,
        Some(c) if is_cjk_ideograph(c) => EdgeClass::CjkChar,
        Some(c) if is_word_char(c) => EdgeClass::WordChar,
        Some(_) => EdgeClass::Separator,
    }
}

fn floor_char_boundary(s: &str, mut index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    while index > 0 && !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn build_tree_from_level(mut level: Vec<Arc<Node>>) -> Arc<Node> {
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(MAX_CHILDREN));
        let mut iter = level.into_iter();
        loop {
            let chunk: Vec<Arc<Node>> = iter.by_ref().take(MAX_CHILDREN).collect();
            if chunk.is_empty() {
                break;
            }
            next.push(Node::internal(chunk));
        }
        level = next;
    }
    level.pop().expect("non-empty level")
}

fn split_opt(node: Option<Arc<Node>>, at: usize) -> (Option<Arc<Node>>, Option<Arc<Node>>) {
    let Some(node) = node else {
        return (None, None);
    };
    if at == 0 {
        return (None, Some(node));
    }
    if at >= node.summary().bytes {
        return (Some(node), None);
    }
    split_node(&node, at)
}

fn split_node(node: &Arc<Node>, at: usize) -> (Option<Arc<Node>>, Option<Arc<Node>>) {
    match node.as_ref() {
        Node::Leaf { text, .. } => {
            assert!(
                text.is_char_boundary(at),
                "split offset {at} is not on a UTF-8 char boundary"
            );
            let left = (!text[..at].is_empty()).then(|| Node::leaf(text[..at].to_owned()));
            let right = (!text[at..].is_empty()).then(|| Node::leaf(text[at..].to_owned()));
            (left, right)
        }
        Node::Internal { children, .. } => {
            let mut offset = 0_usize;
            let mut left_acc: Option<Arc<Node>> = None;
            let mut right_acc: Option<Arc<Node>> = None;
            for child in children {
                let len = child.summary().bytes;
                if offset + len <= at {
                    left_acc = concat_opt(left_acc, Some(child.clone()));
                } else if offset >= at {
                    right_acc = concat_opt(right_acc, Some(child.clone()));
                } else {
                    let (l, r) = split_node(child, at - offset);
                    left_acc = concat_opt(left_acc, l);
                    right_acc = concat_opt(right_acc, r);
                }
                offset += len;
            }
            (left_acc, right_acc)
        }
    }
}

fn concat_opt(left: Option<Arc<Node>>, right: Option<Arc<Node>>) -> Option<Arc<Node>> {
    match (left, right) {
        (None, r) => r,
        (l, None) => l,
        (Some(l), Some(r)) => Some(concat_nodes(l, r)),
    }
}

fn concat_nodes(left: Arc<Node>, right: Arc<Node>) -> Arc<Node> {
    // Merge small adjacent leaves to keep tree depth minimal and prevent fragmentation.
    if let (Node::Leaf { text: lt, .. }, Node::Leaf { text: rt, .. }) =
        (left.as_ref(), right.as_ref())
        && lt.len() + rt.len() <= MAX_LEAF_BYTES
    {
        let mut merged = String::with_capacity(lt.len() + rt.len());
        merged.push_str(lt);
        merged.push_str(rt);
        return Node::leaf(merged);
    }

    let lh = left.height();
    let rh = right.height();
    if lh == rh {
        return Node::internal(vec![left, right]);
    }
    if lh > rh {
        let Node::Internal { children, .. } = left.as_ref() else {
            unreachable!();
        };
        let mut new_children = children.clone();
        let last = new_children.pop().expect("internal node has children");
        let merged = concat_nodes(last, right);
        if merged.height() == lh {
            if let Node::Internal {
                children: merged_children,
                ..
            } = merged.as_ref()
            {
                new_children.extend(merged_children.iter().cloned());
            }
        } else {
            new_children.push(merged);
        }
        rebalance_internal(new_children)
    } else {
        let Node::Internal { children, .. } = right.as_ref() else {
            unreachable!();
        };
        let mut new_children = Vec::with_capacity(children.len() + 1);
        let first = children[0].clone();
        let merged = concat_nodes(left, first);
        if merged.height() == rh {
            if let Node::Internal {
                children: merged_children,
                ..
            } = merged.as_ref()
            {
                new_children.extend(merged_children.iter().cloned());
            }
        } else {
            new_children.push(merged);
        }
        new_children.extend(children[1..].iter().cloned());
        rebalance_internal(new_children)
    }
}

fn rebalance_internal(children: Vec<Arc<Node>>) -> Arc<Node> {
    if children.len() <= MAX_CHILDREN {
        return Node::internal(children);
    }
    let mid = children.len() / 2;
    let right_children = children[mid..].to_vec();
    let left_children = children[..mid].to_vec();
    Node::internal(vec![
        Node::internal(left_children),
        Node::internal(right_children),
    ])
}

fn collect_str(node: &Node, out: &mut String) {
    match node {
        Node::Leaf { text, .. } => out.push_str(text),
        Node::Internal { children, .. } => {
            for child in children {
                collect_str(child, out);
            }
        }
    }
}

fn collect_slice(node: &Node, node_start: usize, range: &Range<usize>, out: &mut String) {
    let node_end = node_start + node.summary().bytes;
    if node_end <= range.start || node_start >= range.end {
        return;
    }
    match node {
        Node::Leaf { text, .. } => {
            let local_start = range.start.saturating_sub(node_start);
            let local_end = (range.end - node_start).min(text.len());
            out.push_str(&text[local_start..local_end]);
        }
        Node::Internal { children, .. } => {
            let mut offset = node_start;
            for child in children {
                collect_slice(child, offset, range, out);
                offset += child.summary().bytes;
            }
        }
    }
}

fn summary_slice(node: &Node, node_start: usize, range: &Range<usize>) -> TextSummary {
    let node_end = node_start + node.summary().bytes;
    if node_end <= range.start || node_start >= range.end {
        return TextSummary::default();
    }
    if node_start >= range.start && node_end <= range.end {
        return node.summary();
    }
    match node {
        Node::Leaf { text, .. } => {
            let local_start = range.start.saturating_sub(node_start);
            let local_end = (range.end - node_start).min(text.len());
            TextSummary::from_text(&text[local_start..local_end])
        }
        Node::Internal { children, .. } => {
            let mut offset = node_start;
            let mut acc = TextSummary::default();
            for child in children {
                let s = summary_slice(child, offset, range);
                acc = TextSummary::combine(acc, s);
                offset += child.summary().bytes;
            }
            acc
        }
    }
}

fn line_to_byte_node(node: &Node, mut target_line: usize) -> usize {
    match node {
        Node::Leaf { text, .. } => {
            let mut seen = 0_usize;
            for idx in memchr::memchr_iter(b'\n', text.as_bytes()) {
                seen += 1;
                if seen == target_line {
                    return idx + 1;
                }
            }
            text.len()
        }
        Node::Internal { children, .. } => {
            let mut byte_acc = 0_usize;
            for child in children {
                let s = child.summary();
                if target_line <= s.lines {
                    return byte_acc + line_to_byte_node(child, target_line);
                }
                target_line -= s.lines;
                byte_acc += s.bytes;
            }
            byte_acc
        }
    }
}

fn floor_char_boundary_node(node: &Node, mut byte_offset: usize) -> usize {
    match node {
        Node::Leaf { text, .. } => floor_char_boundary(text, byte_offset),
        Node::Internal { children, .. } => {
            let mut acc = 0_usize;
            for child in children {
                let len = child.summary().bytes;
                if byte_offset <= len {
                    return acc + floor_char_boundary_node(child, byte_offset);
                }
                byte_offset -= len;
                acc += len;
            }
            acc
        }
    }
}

fn byte_to_line_node(node: &Node, mut byte_offset: usize) -> usize {
    match node {
        Node::Leaf { text, .. } => {
            let clamped = byte_offset.min(text.len());
            memchr::memchr_iter(b'\n', &text.as_bytes()[..clamped]).count()
        }
        Node::Internal { children, .. } => {
            let mut line_acc = 0_usize;
            for child in children {
                let s = child.summary();
                if byte_offset <= s.bytes {
                    return line_acc + byte_to_line_node(child, byte_offset);
                }
                byte_offset -= s.bytes;
                line_acc += s.lines;
            }
            line_acc
        }
    }
}

impl From<&str> for Rope {
    fn from(value: &str) -> Self {
        Self::from_text(value)
    }
}

impl std::str::FromStr for Rope {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_text(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn word_summary_handles_cjk_emoji_and_multiline_paragraphs() {
        let text = "Hello world!\n\n你好世界 rust_lang\nLine four 🚀";
        let rope = Rope::from_text(text);
        let stats = rope.word_stats();
        // Words: Hello, world, 你, 好, 世, 界, rust_lang, Line, four = 9
        assert_eq!(stats.words, 9);
        assert_eq!(stats.cjk_ideographs, 4);
        assert_eq!(stats.paragraphs, 2);
        assert_eq!(rope.len_lines(), 4);
    }

    #[test]
    fn utf16_round_trip_with_surrogate_pairs() {
        let text = "a🚀b\nαβγ\n";
        let rope = Rope::from_text(text);
        // Line 0: 'a' (1 utf16) + '🚀' (2 utf16) + 'b' (1 utf16)
        let pos = rope.byte_to_utf16_pos(1 + '🚀'.len_utf8());
        assert_eq!(
            pos,
            Utf16Pos {
                line: 0,
                col_utf16: 3
            }
        );
        assert_eq!(rope.utf16_pos_to_byte(pos), 1 + '🚀'.len_utf8());
    }

    #[test]
    fn word_summary_paragraph_count_is_associative_across_newline_splits() {
        // Explicit regression: splitting "foo\nbar" right after '\n' must still yield 1 paragraph.
        let left = WordSummary::from_text("foo\n");
        let right = WordSummary::from_text("bar");
        let combined = WordSummary::combine(left, right);
        let whole = WordSummary::from_text("foo\nbar");
        assert_eq!(combined.paragraphs, 1);
        assert_eq!(combined.paragraphs, whole.paragraphs);
        assert_eq!(combined.non_empty_lines, whole.non_empty_lines);

        // Exhaustive check across all 2-way and 3-way split points of tricky multi-paragraph text.
        let sample = "foo\nbar\n\nbaz\n  \nqux\nquux";
        let expected = WordSummary::from_text(sample);
        for i in 0..=sample.len() {
            let a = WordSummary::from_text(&sample[..i]);
            let b = WordSummary::from_text(&sample[i..]);
            let ab = WordSummary::combine(a, b);
            assert_eq!(
                ab.paragraphs, expected.paragraphs,
                "2-way split at {i} failed"
            );
            assert_eq!(
                ab.non_empty_lines, expected.non_empty_lines,
                "2-way line split at {i} failed"
            );
            for j in i..=sample.len() {
                let p1 = WordSummary::from_text(&sample[..i]);
                let p2 = WordSummary::from_text(&sample[i..j]);
                let p3 = WordSummary::from_text(&sample[j..]);
                let left_assoc = WordSummary::combine(WordSummary::combine(p1, p2), p3);
                let right_assoc = WordSummary::combine(p1, WordSummary::combine(p2, p3));
                assert_eq!(left_assoc.paragraphs, expected.paragraphs);
                assert_eq!(right_assoc.paragraphs, expected.paragraphs);
            }
        }
    }

    #[test]
    fn text_summary_crlf_and_rope_eq_are_split_invariant() {
        let crlf_left = TextSummary::from_text("hello\r");
        let crlf_right = TextSummary::from_text("\nworld");
        let crlf_combined = TextSummary::combine(crlf_left, crlf_right);
        assert!(crlf_combined.has_crlf);
        assert!(!crlf_combined.ends_with_cr);
        assert!(!crlf_combined.starts_with_lf);

        // Build identical large text via two different edit sequences so leaf splits differ.
        let base = "alpha\n\nbeta\r\ngamma ".repeat(120);
        let direct = Rope::from_text(&base);
        let mut incremental = Rope::new();
        for chunk in base.as_bytes().chunks(73) {
            let s = std::str::from_utf8(chunk).expect("ascii");
            let end = incremental.len_bytes();
            incremental.insert(end, s);
        }
        assert_eq!(direct, incremental);
        assert_eq!(direct.summary().has_crlf, incremental.summary().has_crlf);
        assert_eq!(
            direct.word_stats().paragraphs,
            incremental.word_stats().paragraphs
        );
    }

    #[test]
    fn utf16_pos_floors_mid_char_offsets_and_strips_crlf() {
        let rope = Rope::from_text("a🚀b\r\nc\r\n");
        // Byte 2 and 3 lie inside the 4-byte '🚀' starting at byte 1.
        assert_eq!(
            rope.byte_to_utf16_pos(2),
            Utf16Pos {
                line: 0,
                col_utf16: 1
            }
        );
        assert_eq!(
            rope.byte_to_utf16_pos(3),
            Utf16Pos {
                line: 0,
                col_utf16: 1
            }
        );
        // Clamped col past end of CRLF line must stop before '\r', not include '\r'.
        assert_eq!(
            rope.utf16_pos_to_byte(Utf16Pos {
                line: 0,
                col_utf16: 99
            }),
            1 + '🚀'.len_utf8() + 1
        );
    }

    proptest! {
        #[test]
        fn rope_matches_string_oracle_across_random_edits(
            initial in "[a-zA-Z0-9 \n\t_.,!你好🚀]{0,4000}",
            ops in proptest::collection::vec((0usize..5000, 0usize..120, "[a-zA-Z0-9 \n_你🚀]{0,80}"), 1..40)
        ) {
            let mut rope = Rope::from_text(&initial);
            let mut oracle = initial;

            for (raw_pos, raw_del, insert_str) in ops {
                let pos = floor_char_boundary(&oracle, raw_pos.min(oracle.len()));
                let end = floor_char_boundary(&oracle, (pos + raw_del).min(oracle.len()));
                rope.replace(pos..end, &insert_str);
                oracle.replace_range(pos..end, &insert_str);

                prop_assert_eq!(rope.to_string_owned(), oracle.as_str());
                let expected_summary = TextSummary::from_text(&oracle);
                prop_assert_eq!(rope.summary().bytes, expected_summary.bytes);
                prop_assert_eq!(rope.summary().chars, expected_summary.chars);
                prop_assert_eq!(rope.summary().utf16_units, expected_summary.utf16_units);
                prop_assert_eq!(rope.summary().lines, expected_summary.lines);
                prop_assert_eq!(rope.word_stats().words, expected_summary.word_stats.words);
                prop_assert_eq!(rope.word_stats().chars_no_ws, expected_summary.word_stats.chars_no_ws);
                prop_assert_eq!(rope.word_stats().cjk_ideographs, expected_summary.word_stats.cjk_ideographs);
                prop_assert_eq!(rope.word_stats().paragraphs, expected_summary.word_stats.paragraphs);
                prop_assert_eq!(rope.word_stats().non_empty_lines, expected_summary.word_stats.non_empty_lines);
            }
        }
    }
}
