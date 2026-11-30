//! Composable Vim/Neovim motions and `mini.ai`-style text objects over [`ecclesia_text::Rope`].
//!
//! Every public entry point guarantees that all returned byte offsets lie within `0..=rope.len_bytes()`
//! and sit strictly on valid UTF-8 character boundaries, including across CRLF line endings, CJK
//! ideographs, and multi-byte emoji clusters.

use std::ops::Range;

use ecclesia_text::Rope;
use serde::{Deserialize, Serialize};

/// Composable Vim cursor motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Motion {
    /// Move left within the current line (`h`).
    Left,
    /// Move right within the current line (`l`).
    Right,
    /// Move up one line preserving character column (`k`).
    Up,
    /// Move down one line preserving character column (`j`).
    Down,
    /// Jump forward to the start of the next word (`w`).
    WordForward,
    /// Jump forward to the end of the current/next word (`e`).
    WordEnd,
    /// Jump backward to the start of the current/previous word (`b`).
    WordBack,
    /// Jump to byte column 0 of the current line (`0`).
    LineStart,
    /// Jump to the first non-whitespace character of the current line (`^`).
    FirstNonBlank,
    /// Jump to the last character of the current line (`$`).
    LineEnd,
    /// Jump to the start of the document (`gg`).
    DocStart,
    /// Jump to the last line of the document (`G`).
    DocEnd,
    /// Jump to an explicit 1-based line number (e.g. `1G`, `42G`, `d1G`).
    GotoLine(usize),
    /// Inline character search (`f`, `F`, `t`, `T`).
    FindChar {
        /// Target Unicode scalar character to locate on the current line.
        ch: char,
        /// `true` for forward (`f`/`t`), `false` for backward (`F`/`T`).
        forward: bool,
        /// `true` to stop one character short of `ch` (`t`/`T`), `false` to land on `ch` (`f`/`F`).
        till: bool,
    },
    /// Jump to the matching delimiter pair (`%`).
    MatchingBracket,
}

impl Motion {
    /// Constructs a forward `f<ch>` motion.
    #[must_use]
    pub const fn find_forward(ch: char) -> Self {
        Self::FindChar {
            ch,
            forward: true,
            till: false,
        }
    }

    /// Constructs a backward `F<ch>` motion.
    #[must_use]
    pub const fn find_backward(ch: char) -> Self {
        Self::FindChar {
            ch,
            forward: false,
            till: false,
        }
    }

    /// Constructs a forward `t<ch>` motion.
    #[must_use]
    pub const fn till_forward(ch: char) -> Self {
        Self::FindChar {
            ch,
            forward: true,
            till: true,
        }
    }

    /// Constructs a backward `T<ch>` motion.
    #[must_use]
    pub const fn till_backward(ch: char) -> Self {
        Self::FindChar {
            ch,
            forward: false,
            till: true,
        }
    }

    /// Returns `true` if Vim treats this motion as linewise when combined with an operator.
    #[must_use]
    pub const fn is_linewise(self) -> bool {
        matches!(
            self,
            Self::Up | Self::Down | Self::DocStart | Self::DocEnd | Self::GotoLine(_)
        )
    }

    /// Returns `true` if Vim treats this motion as inclusive of its destination character.
    #[must_use]
    pub const fn is_inclusive(self) -> bool {
        matches!(
            self,
            Self::WordEnd
                | Self::LineEnd
                | Self::FindChar { forward: true, .. }
                | Self::MatchingBracket
        )
    }
}

/// Text object category (standard Vim plus `mini.ai` extensions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextObjectKind {
    /// Keyword or punctuation word (`w`).
    Word,
    /// Whitespace-delimited WORD (`W`).
    BigWord,
    /// Single-line delimited quote (`"`, `'`, `` ` ``).
    Quote(char),
    /// Parentheses pair `(...)` (`(` / `)` / `b`).
    Parens,
    /// Square brackets pair `[...]` (`[` / `]`).
    Brackets,
    /// Curly braces pair `{...}` (`{` / `}` / `B`).
    Braces,
    /// Angle brackets pair `<...>` (`<` / `>`).
    AngleBrackets,
    /// Contiguous block of non-blank lines (`p`).
    Paragraph,
    /// `mini.ai` subword segment (`e`: camelCase / PascalCase / snake_case / kebab-case).
    SubWord,
    /// `mini.ai` entire buffer (`g`).
    EntireBuffer,
}

/// Whether a text object excludes or includes its surrounding delimiter or whitespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextObjectScope {
    /// Inner content excluding delimiters/padding (`i`).
    Inner,
    /// Outer span including delimiters/padding (`a`).
    Around,
}

/// Directional search mode for `mini.ai`-style text object resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextObjectDirection {
    /// Enclosing or nearest forward object (`i<obj>` / `a<obj>`).
    #[default]
    Current,
    /// Next object strictly after the cursor (`in<obj>` / `an<obj>`).
    Next,
    /// Previous object strictly before the cursor (`il<obj>` / `al<obj>`).
    Last,
}

/// Clamps `byte_offset` to a valid UTF-8 character boundary within `0..=rope.len_bytes()`.
#[must_use]
pub fn clamp_char_boundary(rope: &Rope, byte_offset: usize) -> usize {
    let total = rope.len_bytes();
    if total == 0 {
        return 0;
    }
    let clamped = byte_offset.min(total);
    let line = rope.byte_to_line(clamped);
    let (line_start, line_text) = line_slice(rope, line);
    let rel = clamped.saturating_sub(line_start).min(line_text.len());
    line_start + floor_char_boundary(&line_text, rel)
}

/// Resolves `motion` repeated `count` times starting at `cursor_byte` over `rope`.
///
/// Always returns a valid UTF-8 character boundary within `0..=rope.len_bytes()`.
#[must_use]
pub fn resolve_motion(rope: &Rope, cursor_byte: usize, motion: Motion, count: usize) -> usize {
    if rope.is_empty() {
        return 0;
    }

    let cursor = clamp_char_boundary(rope, cursor_byte);
    try_resolve_motion(rope, cursor, motion, count).unwrap_or(cursor)
}

/// Resolves `motion` repeated `count` times starting at `cursor_byte`, returning `None` when a
/// fallible search motion (`FindChar` or `MatchingBracket`) finds no match.
#[must_use]
pub(crate) fn try_resolve_motion(
    rope: &Rope,
    cursor_byte: usize,
    motion: Motion,
    count: usize,
) -> Option<usize> {
    if rope.is_empty() {
        return match motion {
            Motion::FindChar { .. } | Motion::MatchingBracket => None,
            _ => Some(0),
        };
    }

    let cursor = clamp_char_boundary(rope, cursor_byte);
    let reps = count.max(1);

    let target = match motion {
        Motion::Left => move_left(rope, cursor, reps),
        Motion::Right => move_right(rope, cursor, reps),
        Motion::Up => move_vertical(rope, cursor, true, reps),
        Motion::Down => move_vertical(rope, cursor, false, reps),
        Motion::LineStart => {
            let line = rope.byte_to_line(cursor);
            rope.line_to_byte(line)
        }
        Motion::FirstNonBlank => first_non_blank_on_line(rope, rope.byte_to_line(cursor)),
        Motion::LineEnd => {
            let cur_line = rope.byte_to_line(cursor);
            let target_line = cur_line
                .saturating_add(reps.saturating_sub(1))
                .min(last_document_line(rope));
            last_char_on_line(rope, target_line)
        }
        Motion::DocStart => {
            if count > 1 {
                let target_line = (count - 1).min(last_document_line(rope));
                first_non_blank_on_line(rope, target_line)
            } else {
                0
            }
        }
        Motion::DocEnd => {
            if count > 1 {
                let target_line = (count - 1).min(last_document_line(rope));
                first_non_blank_on_line(rope, target_line)
            } else {
                let last_line = last_document_line(rope);
                first_non_blank_on_line(rope, last_line)
            }
        }
        Motion::GotoLine(line_1based) => {
            let target_line = line_1based.saturating_sub(1).min(last_document_line(rope));
            first_non_blank_on_line(rope, target_line)
        }
        Motion::WordForward => {
            let text = rope.to_string_owned();
            move_word_forward(&text, cursor, reps)
        }
        Motion::WordEnd => {
            let text = rope.to_string_owned();
            move_word_end(&text, cursor, reps)
        }
        Motion::WordBack => {
            let text = rope.to_string_owned();
            move_word_back(&text, cursor, reps)
        }
        Motion::FindChar { ch, forward, till } => {
            find_char_on_line(rope, cursor, ch, forward, till, reps)?
        }
        Motion::MatchingBracket => {
            let text = rope.to_string_owned();
            find_matching_bracket(&text, cursor)?
        }
    };

    Some(clamp_char_boundary(rope, target))
}

fn last_document_line(rope: &Rope) -> usize {
    let mut last = rope.len_lines().saturating_sub(1);
    if last > 0 && rope.line_to_byte(last) == rope.len_bytes() {
        // Ignore the phantom empty trailing line after a final `\n`.
        last -= 1;
    }
    last
}

/// Resolves a text object (`kind`, `scope`, `dir`) relative to `cursor_byte` in `rope`.
///
/// Returned ranges always satisfy `start <= end <= rope.len_bytes()`, with both endpoints
/// guaranteed to sit on valid UTF-8 character boundaries.
#[must_use]
pub fn resolve_text_object(
    rope: &Rope,
    cursor_byte: usize,
    kind: TextObjectKind,
    scope: TextObjectScope,
    dir: TextObjectDirection,
) -> Option<Range<usize>> {
    if kind == TextObjectKind::EntireBuffer {
        return Some(0..rope.len_bytes());
    }
    if rope.is_empty() {
        return None;
    }

    let cursor = clamp_char_boundary(rope, cursor_byte);
    let text = rope.to_string_owned();

    let range = match kind {
        TextObjectKind::EntireBuffer => Some(0..text.len()),
        TextObjectKind::Word => resolve_word_object(&text, cursor, scope, dir, false),
        TextObjectKind::BigWord => resolve_word_object(&text, cursor, scope, dir, true),
        TextObjectKind::Quote(quote) => resolve_quote_object(&text, cursor, quote, scope, dir),
        TextObjectKind::Parens => resolve_pair_object(&text, cursor, '(', ')', scope, dir),
        TextObjectKind::Brackets => resolve_pair_object(&text, cursor, '[', ']', scope, dir),
        TextObjectKind::Braces => resolve_pair_object(&text, cursor, '{', '}', scope, dir),
        TextObjectKind::AngleBrackets => resolve_pair_object(&text, cursor, '<', '>', scope, dir),
        TextObjectKind::Paragraph => resolve_paragraph_object(&text, cursor, scope, dir),
        TextObjectKind::SubWord => resolve_subword_object(&text, cursor, scope, dir),
    }?;

    let start = floor_char_boundary(&text, range.start.min(text.len()));
    let end = floor_char_boundary(&text, range.end.min(text.len()));
    if start <= end {
        Some(start..end)
    } else {
        Some(end..start)
    }
}

/// Returns the byte offset of the character immediately following `byte_offset`, or `rope.len_bytes()`.
#[must_use]
pub(crate) fn next_char_boundary(rope: &Rope, byte_offset: usize) -> usize {
    let clamped = clamp_char_boundary(rope, byte_offset);
    if clamped >= rope.len_bytes() {
        return rope.len_bytes();
    }
    let line = rope.byte_to_line(clamped);
    let (line_start, line_text) = line_slice(rope, line);
    let rel = clamped - line_start;
    match line_text[rel..].chars().next() {
        Some(ch) => clamped + ch.len_utf8(),
        None => clamped,
    }
}

/// Returns the byte offset of the character immediately preceding `byte_offset`, or `0`.
#[must_use]
pub(crate) fn prev_char_boundary(rope: &Rope, byte_offset: usize) -> usize {
    let clamped = clamp_char_boundary(rope, byte_offset);
    if clamped == 0 {
        return 0;
    }
    let line = rope.byte_to_line(clamped);
    let (line_start, line_text) = line_slice(rope, line);
    let rel = clamped - line_start;
    if rel > 0
        && let Some(ch) = line_text[..rel].chars().next_back()
    {
        return clamped - ch.len_utf8();
    }
    // Cursor is at start of a line > 0; step onto the previous line's trailing '\n'.
    let prev_line = line.saturating_sub(1);
    let (prev_start, prev_text) = line_slice(rope, prev_line);
    match prev_text.chars().next_back() {
        Some(ch) => prev_start + prev_text.len() - ch.len_utf8(),
        None => prev_start,
    }
}

/// Returns `(line_start_byte, line_end_byte_including_newline)` for `line`.
#[must_use]
pub(crate) fn line_byte_bounds(rope: &Rope, line: usize) -> Range<usize> {
    let clamped_line = line.min(rope.len_lines().saturating_sub(1));
    let start = rope.line_to_byte(clamped_line);
    let end = if clamped_line + 1 < rope.len_lines() {
        rope.line_to_byte(clamped_line + 1)
    } else {
        rope.len_bytes()
    };
    start..end
}

/// Returns `(line_start_byte, content_end_byte_excluding_crlf)` for `line`.
#[must_use]
pub(crate) fn line_content_bounds(rope: &Rope, line: usize) -> Range<usize> {
    let bounds = line_byte_bounds(rope, line);
    let text = rope.slice(bounds.clone());
    let content = strip_line_ending(&text);
    bounds.start..(bounds.start + content.len())
}

/// Clamps `byte_offset` onto a valid Normal-mode character position on its current line.
#[must_use]
pub(crate) fn clamp_normal_cursor(rope: &Rope, byte_offset: usize) -> usize {
    if rope.is_empty() {
        return 0;
    }
    let safe = clamp_char_boundary(rope, byte_offset);
    let line = rope.byte_to_line(safe);
    let last = last_char_on_line(rope, line);
    safe.min(last)
}

fn line_slice(rope: &Rope, line: usize) -> (usize, String) {
    let bounds = line_byte_bounds(rope, line);
    let text = rope.slice(bounds.clone());
    (bounds.start, text)
}

fn strip_line_ending(line: &str) -> &str {
    match line.strip_suffix('\n') {
        Some(without_lf) => without_lf.strip_suffix('\r').unwrap_or(without_lf),
        None => line.strip_suffix('\r').unwrap_or(line),
    }
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn last_char_on_line(rope: &Rope, line: usize) -> usize {
    let (line_start, line_text) = line_slice(rope, line);
    let content = strip_line_ending(&line_text);
    match content.chars().next_back() {
        Some(ch) => line_start + content.len() - ch.len_utf8(),
        None => line_start,
    }
}

fn first_non_blank_on_line(rope: &Rope, line: usize) -> usize {
    let (line_start, line_text) = line_slice(rope, line);
    let content = strip_line_ending(&line_text);
    for (idx, ch) in content.char_indices() {
        if !ch.is_whitespace() {
            return line_start + idx;
        }
    }
    line_start
}

fn move_left(rope: &Rope, cursor: usize, count: usize) -> usize {
    let line = rope.byte_to_line(cursor);
    let (line_start, line_text) = line_slice(rope, line);
    let content = strip_line_ending(&line_text);
    let rel = cursor.saturating_sub(line_start).min(content.len());
    let rel = floor_char_boundary(content, rel);
    let mut pos = rel;
    for _ in 0..count {
        if pos == 0 {
            break;
        }
        if let Some(ch) = content[..pos].chars().next_back() {
            pos -= ch.len_utf8();
        } else {
            break;
        }
    }
    line_start + pos
}

fn move_right(rope: &Rope, cursor: usize, count: usize) -> usize {
    let line = rope.byte_to_line(cursor);
    let (line_start, line_text) = line_slice(rope, line);
    let content = strip_line_ending(&line_text);
    if content.is_empty() {
        return line_start;
    }
    let last_start = content
        .chars()
        .next_back()
        .map_or(0, |ch| content.len() - ch.len_utf8());
    let mut pos = floor_char_boundary(content, cursor.saturating_sub(line_start).min(last_start));
    for _ in 0..count {
        if pos >= last_start {
            break;
        }
        if let Some(ch) = content[pos..].chars().next() {
            let next = pos + ch.len_utf8();
            if next <= last_start {
                pos = next;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    line_start + pos
}

fn move_vertical(rope: &Rope, cursor: usize, up: bool, lines: usize) -> usize {
    let cur_line = rope.byte_to_line(cursor);
    let (cur_start, cur_text) = line_slice(rope, cur_line);
    let cur_content = strip_line_ending(&cur_text);
    let cur_rel = floor_char_boundary(
        cur_content,
        cursor.saturating_sub(cur_start).min(cur_content.len()),
    );
    let col_chars = cur_content[..cur_rel].chars().count();

    let max_line = rope.len_lines().saturating_sub(1);
    let target_line = if up {
        cur_line.saturating_sub(lines)
    } else {
        cur_line.saturating_add(lines).min(max_line)
    };

    let (target_start, target_text) = line_slice(rope, target_line);
    let target_content = strip_line_ending(&target_text);
    if target_content.is_empty() {
        return target_start;
    }

    let mut last_idx = 0;
    for (char_idx, (byte_idx, _)) in target_content.char_indices().enumerate() {
        last_idx = byte_idx;
        if char_idx == col_chars {
            return target_start + byte_idx;
        }
    }
    target_start + last_idx
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Punct,
    Space,
}

fn classify_char(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn move_word_forward(text: &str, start: usize, count: usize) -> usize {
    let mut pos = floor_char_boundary(text, start.min(text.len()));
    for _ in 0..count {
        if pos >= text.len() {
            return text.len();
        }
        let Some(first) = text[pos..].chars().next() else {
            return text.len();
        };
        let first_class = classify_char(first);
        if first_class != CharClass::Space {
            while let Some(ch) = text[pos..].chars().next() {
                if classify_char(ch) == first_class {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
        }
        let mut saw_newline = false;
        while let Some(ch) = text[pos..].chars().next() {
            if ch == '\n' {
                pos += 1;
                if saw_newline {
                    // Stop on blank line just like Vim `w`.
                    break;
                }
                saw_newline = true;
            } else if ch.is_whitespace() {
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    pos
}

fn move_word_end(text: &str, start: usize, count: usize) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut pos = floor_char_boundary(text, start.min(text.len()));
    for _ in 0..count {
        if pos >= text.len() {
            break;
        }
        // Advance past the current character first.
        if let Some(ch) = text[pos..].chars().next() {
            pos += ch.len_utf8();
        }
        // Skip whitespace.
        while let Some(ch) = text[pos..].chars().next() {
            if ch.is_whitespace() {
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
        let Some(first) = text[pos..].chars().next() else {
            // Reached EOF; land on last char of buffer.
            return text
                .chars()
                .next_back()
                .map_or(0, |c| text.len() - c.len_utf8());
        };
        let class = classify_char(first);
        let mut last_start = pos;
        while let Some(ch) = text[pos..].chars().next() {
            if classify_char(ch) == class {
                last_start = pos;
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
        pos = last_start;
    }
    pos
}

fn move_word_back(text: &str, start: usize, count: usize) -> usize {
    let mut pos = floor_char_boundary(text, start.min(text.len()));
    for _ in 0..count {
        if pos == 0 {
            return 0;
        }
        // Step one char back.
        if let Some(ch) = text[..pos].chars().next_back() {
            pos -= ch.len_utf8();
        }
        // Skip whitespace backward.
        while pos > 0 {
            let Some(ch) = text[..pos].chars().next_back() else {
                break;
            };
            if text[pos..].chars().next().is_some_and(char::is_whitespace) {
                pos -= ch.len_utf8();
            } else {
                break;
            }
        }
        let Some(cur) = text[pos..].chars().next() else {
            return 0;
        };
        if cur.is_whitespace() {
            return 0;
        }
        let class = classify_char(cur);
        while pos > 0 {
            let Some(prev) = text[..pos].chars().next_back() else {
                break;
            };
            if classify_char(prev) == class {
                pos -= prev.len_utf8();
            } else {
                break;
            }
        }
    }
    pos
}

fn find_char_on_line(
    rope: &Rope,
    cursor: usize,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
) -> Option<usize> {
    let line = rope.byte_to_line(cursor);
    let (line_start, line_text) = line_slice(rope, line);
    let content = strip_line_ending(&line_text);
    let rel = floor_char_boundary(
        content,
        cursor.saturating_sub(line_start).min(content.len()),
    );

    if forward {
        let cur_ch = content[rel..].chars().next()?;
        let search_start = rel + cur_ch.len_utf8();
        let mut seen = 0_usize;
        let mut prev_byte = rel;
        for (offset, ch) in content[search_start..].char_indices() {
            let abs_rel = search_start + offset;
            if ch == target {
                seen += 1;
                if seen == count {
                    return Some(if till {
                        line_start + prev_byte
                    } else {
                        line_start + abs_rel
                    });
                }
            }
            prev_byte = abs_rel;
        }
        None
    } else {
        let mut seen = 0_usize;
        let mut last_after = rel;
        for (abs_rel, ch) in content[..rel].char_indices().rev() {
            if ch == target {
                seen += 1;
                if seen == count {
                    return Some(if till {
                        line_start + last_after
                    } else {
                        line_start + abs_rel
                    });
                }
            }
            last_after = abs_rel;
        }
        None
    }
}

fn find_matching_bracket(text: &str, cursor: usize) -> Option<usize> {
    let cursor = floor_char_boundary(text, cursor.min(text.len()));
    let line_end = text[cursor..]
        .find('\n')
        .map_or(text.len(), |off| cursor + off);

    // Locate the first bracket at or after cursor on the current line (standard Vim `%`).
    let mut anchor: Option<(usize, char)> = None;
    for (off, ch) in text[cursor..line_end].char_indices() {
        if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}') {
            anchor = Some((cursor + off, ch));
            break;
        }
    }
    let (anchor_pos, bracket) = anchor?;

    match bracket {
        '(' | '[' | '{' => {
            let close = match bracket {
                '(' => ')',
                '[' => ']',
                _ => '}',
            };
            let mut depth = 0_usize;
            for (off, ch) in text[anchor_pos..].char_indices() {
                if ch == bracket {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(anchor_pos + off);
                    }
                }
            }
            None
        }
        ')' | ']' | '}' => {
            let open = match bracket {
                ')' => '(',
                ']' => '[',
                _ => '{',
            };
            let mut depth = 0_usize;
            for (pos, ch) in text[..=anchor_pos].char_indices().rev() {
                if ch == bracket {
                    depth += 1;
                } else if ch == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some(pos);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn resolve_word_object(
    text: &str,
    cursor: usize,
    scope: TextObjectScope,
    dir: TextObjectDirection,
    big_word: bool,
) -> Option<Range<usize>> {
    // Tokenize buffer into contiguous runs by class.
    let mut tokens: Vec<(Range<usize>, bool)> = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some((start, first)) = iter.next() {
        let is_ws = first.is_whitespace();
        let class = classify_char(first);
        let mut end = start + first.len_utf8();
        while let Some(&(idx, next)) = iter.peek() {
            let same = if big_word {
                next.is_whitespace() == is_ws
            } else {
                classify_char(next) == class
            };
            if same {
                end = idx + next.len_utf8();
                iter.next();
            } else {
                break;
            }
        }
        tokens.push((start..end, is_ws));
    }

    if tokens.is_empty() {
        return None;
    }

    let chosen_idx = match dir {
        TextObjectDirection::Current => {
            let pos = cursor.min(text.len().saturating_sub(1));
            tokens
                .iter()
                .position(|(r, _)| r.start <= pos && pos < r.end)
                .or_else(|| Some(tokens.len() - 1))?
        }
        TextObjectDirection::Next => tokens
            .iter()
            .position(|(r, is_ws)| !*is_ws && r.start > cursor)?,
        TextObjectDirection::Last => tokens
            .iter()
            .rposition(|(r, is_ws)| !*is_ws && r.end <= cursor)?,
    };

    let (base, is_ws) = &tokens[chosen_idx];
    let mut range = base.clone();

    if scope == TextObjectScope::Around && !*is_ws {
        // Include trailing horizontal whitespace if present; otherwise leading horizontal whitespace.
        let mut end = range.end;
        while let Some(ch) = text[end..].chars().next() {
            if ch == ' ' || ch == '\t' {
                end += ch.len_utf8();
            } else {
                break;
            }
        }
        if end > range.end {
            range.end = end;
        } else {
            let mut start = range.start;
            while start > 0 {
                let Some(ch) = text[..start].chars().next_back() else {
                    break;
                };
                if ch == ' ' || ch == '\t' {
                    start -= ch.len_utf8();
                } else {
                    break;
                }
            }
            range.start = start;
        }
    }

    Some(range)
}

fn resolve_quote_object(
    text: &str,
    cursor: usize,
    quote: char,
    scope: TextObjectScope,
    dir: TextObjectDirection,
) -> Option<Range<usize>> {
    // Quotes are scoped to the current line (standard Vim behavior).
    let line_start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cursor..]
        .find('\n')
        .map_or(text.len(), |off| cursor + off);
    let line = strip_line_ending(&text[line_start..line_end]);

    let mut positions = Vec::new();
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            positions.push(line_start + idx);
        }
    }

    let pairs: Vec<(usize, usize)> = positions
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| (chunk[0], chunk[1]))
        .collect();

    let (open, close) = select_pair(&pairs, cursor, dir)?;
    let qlen = quote.len_utf8();
    match scope {
        TextObjectScope::Inner => Some((open + qlen)..close),
        TextObjectScope::Around => Some(open..(close + qlen)),
    }
}

fn resolve_pair_object(
    text: &str,
    cursor: usize,
    open_ch: char,
    close_ch: char,
    scope: TextObjectScope,
    dir: TextObjectDirection,
) -> Option<Range<usize>> {
    let mut stack = Vec::new();
    let mut pairs = Vec::new();

    for (idx, ch) in text.char_indices() {
        if ch == open_ch {
            stack.push(idx);
        } else if ch == close_ch
            && let Some(open_idx) = stack.pop()
        {
            pairs.push((open_idx, idx));
        }
    }

    let (open, close) = select_pair(&pairs, cursor, dir)?;
    match scope {
        TextObjectScope::Inner => Some((open + open_ch.len_utf8())..close),
        TextObjectScope::Around => Some(open..(close + close_ch.len_utf8())),
    }
}

fn select_pair(
    pairs: &[(usize, usize)],
    cursor: usize,
    dir: TextObjectDirection,
) -> Option<(usize, usize)> {
    match dir {
        TextObjectDirection::Current => {
            // Innermost enclosing pair (smallest span).
            let enclosing = pairs
                .iter()
                .copied()
                .filter(|&(o, c)| o <= cursor && cursor <= c)
                .min_by_key(|&(o, c)| c - o);
            if enclosing.is_some() {
                return enclosing;
            }
            // Fallback: nearest pair starting after cursor (Vim / mini.ai convenience).
            pairs
                .iter()
                .copied()
                .filter(|&(o, _)| o >= cursor)
                .min_by_key(|&(o, c)| (o, c))
        }
        TextObjectDirection::Next => pairs
            .iter()
            .copied()
            .filter(|&(o, _)| o > cursor)
            .min_by_key(|&(o, c)| (o, c)),
        TextObjectDirection::Last => pairs
            .iter()
            .copied()
            .filter(|&(_, c)| c < cursor)
            .max_by_key(|&(o, c)| (c, o)),
    }
}

fn resolve_paragraph_object(
    text: &str,
    cursor: usize,
    scope: TextObjectScope,
    dir: TextObjectDirection,
) -> Option<Range<usize>> {
    // Collect line spans: (start, end_including_nl, is_blank).
    let mut lines = Vec::new();
    let mut offset = 0_usize;
    for chunk in text.split_inclusive('\n') {
        let content = strip_line_ending(chunk);
        let is_blank = content.chars().all(char::is_whitespace);
        lines.push((offset, offset + chunk.len(), is_blank));
        offset += chunk.len();
    }
    if lines.is_empty() {
        return None;
    }

    // Group contiguous non-blank lines into paragraphs.
    let mut paras: Vec<(usize, usize)> = Vec::new();
    let mut idx = 0;
    while idx < lines.len() {
        if !lines[idx].2 {
            let start = idx;
            while idx < lines.len() && !lines[idx].2 {
                idx += 1;
            }
            paras.push((start, idx));
        } else {
            idx += 1;
        }
    }
    if paras.is_empty() {
        return None;
    }

    let cur_line = lines
        .iter()
        .position(|&(s, e, _)| cursor >= s && cursor < e)
        .unwrap_or(lines.len() - 1);

    let chosen_para = match dir {
        TextObjectDirection::Current => paras
            .iter()
            .copied()
            .find(|&(s, e)| cur_line >= s && cur_line < e)
            .or_else(|| paras.iter().copied().find(|&(s, _)| s > cur_line))
            .or_else(|| paras.last().copied())?,
        TextObjectDirection::Next => paras.iter().copied().find(|&(s, _)| s > cur_line)?,
        TextObjectDirection::Last => paras.iter().copied().rfind(|&(_, e)| e <= cur_line)?,
    };

    let (p_start_line, p_end_line) = chosen_para;
    let mut start_byte = lines[p_start_line].0;
    let mut end_byte = lines[p_end_line - 1].1;

    if scope == TextObjectScope::Around {
        // Include trailing blank lines if present; otherwise leading blank lines.
        let mut after = p_end_line;
        while after < lines.len() && lines[after].2 {
            end_byte = lines[after].1;
            after += 1;
        }
        if after == p_end_line {
            let mut before = p_start_line;
            while before > 0 && lines[before - 1].2 {
                before -= 1;
                start_byte = lines[before].0;
            }
        }
    }

    Some(start_byte..end_byte)
}

fn resolve_subword_object(
    text: &str,
    cursor: usize,
    scope: TextObjectScope,
    dir: TextObjectDirection,
) -> Option<Range<usize>> {
    let segments = collect_subwords(text);
    if segments.is_empty() {
        return None;
    }

    let chosen = match dir {
        TextObjectDirection::Current => segments
            .iter()
            .find(|&r| r.start <= cursor && cursor < r.end)
            .cloned()
            .or_else(|| segments.iter().find(|&r| r.start >= cursor).cloned())?,
        TextObjectDirection::Next => segments.iter().find(|&r| r.start > cursor).cloned()?,
        TextObjectDirection::Last => segments.iter().cloned().rfind(|r| r.end <= cursor)?,
    };

    if scope == TextObjectScope::Inner {
        return Some(chosen);
    }

    // Around: include trailing `_` or `-` separator if present, otherwise leading `_` or `-`.
    let mut range = chosen;
    if let Some(ch) = text[range.end..].chars().next()
        && matches!(ch, '_' | '-')
    {
        range.end += ch.len_utf8();
        return Some(range);
    }
    if range.start > 0
        && let Some(ch) = text[..range.start].chars().next_back()
        && matches!(ch, '_' | '-')
    {
        range.start -= ch.len_utf8();
    }
    Some(range)
}

/// Splits `text` into camelCase / PascalCase / snake_case / kebab-case alphanumeric subwords.
fn collect_subwords(text: &str) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut segments = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        if !chars[i].1.is_alphanumeric() {
            i += 1;
            continue;
        }
        // Gather one contiguous alphanumeric run (delimited by `_`, `-`, whitespace, punct).
        let run_start = i;
        while i < chars.len() && chars[i].1.is_alphanumeric() {
            i += 1;
        }
        let run = &chars[run_start..i];
        split_camel_run(run, &mut segments);
    }

    segments
}

fn split_camel_run(run: &[(usize, char)], out: &mut Vec<Range<usize>>) {
    if run.is_empty() {
        return;
    }
    let mut seg_start = 0_usize;
    for idx in 1..run.len() {
        let prev = run[idx - 1].1;
        let curr = run[idx].1;
        let next = run.get(idx + 1).map(|&(_, c)| c);

        let lower_or_digit_to_upper =
            (prev.is_lowercase() || prev.is_numeric()) && curr.is_uppercase();
        let acronym_to_word =
            prev.is_uppercase() && curr.is_uppercase() && next.is_some_and(char::is_lowercase);

        if lower_or_digit_to_upper || acronym_to_word {
            let start_byte = run[seg_start].0;
            let end_byte = run[idx].0;
            out.push(start_byte..end_byte);
            seg_start = idx;
        }
    }
    let start_byte = run[seg_start].0;
    let (last_pos, last_ch) = run[run.len() - 1];
    out.push(start_byte..(last_pos + last_ch.len_utf8()));
}
