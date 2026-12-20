//! Structural editing primitives: auto-pairs, universal surround, and smart delimiter text objects.
//!
//! Pure-Rust, allocation-minimal helpers operating directly on UTF-8 `&str` slices and byte
//! offsets without any UI or windowing dependencies.

#![forbid(unsafe_code)]

use std::ops::Range;

use serde::{Deserialize, Serialize};

// ============================================================================
// 1. Auto-Pairs
// ============================================================================

/// Result of an auto-pair decision from [`try_auto_pair_char`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AutoPairEdit {
    /// Text to insert at the cursor (empty when `skip_existing_closer` is `true`).
    pub insert_text: String,
    /// Number of characters to move the cursor backward after inserting `insert_text`.
    pub cursor_back_chars: usize,
    /// When `true`, advance the cursor past the matching closing delimiter already at the cursor
    /// instead of inserting a duplicate character.
    pub skip_existing_closer: bool,
}

/// Evaluates whether typing `typed` at `cursor_byte` in `text` should auto-pair or skip over an
/// existing closing delimiter.
///
/// Handles `(`, `[`, `{`, `"`, `'`, `` ` ``, and `$`:
/// - If `typed` is a closing delimiter (`)`, `]`, `}`, `"`, `'`, `` ` ``, `$`) and the character
///   immediately at `cursor_byte` equals `typed`, returns an edit with `skip_existing_closer: true`.
/// - For opening delimiters, suppresses pairing when the character immediately following
///   `cursor_byte` is alphanumeric (e.g. typing `(` before `foo`).
/// - For quotes (`'` and `"`), also suppresses pairing when immediately preceded by an
///   alphanumeric character (so contractions like `don't` do not auto-pair).
#[must_use]
pub fn try_auto_pair_char(text: &str, cursor_byte: usize, typed: char) -> Option<AutoPairEdit> {
    let cursor = floor_char_boundary(text, cursor_byte);
    let prev_char = text[..cursor].chars().next_back();
    let next_char = text[cursor..].chars().next();

    // 1. Skip over an existing closing delimiter already sitting at the cursor.
    if is_auto_pair_closer(typed) && next_char == Some(typed) {
        return Some(AutoPairEdit {
            insert_text: String::new(),
            cursor_back_chars: 0,
            skip_existing_closer: true,
        });
    }

    // 2. Check if `typed` opens an auto-pair.
    let closer = auto_pair_closer_for(typed)?;

    // Suppress opening pair directly before an alphanumeric character (e.g. `(|foo`).
    if next_char.is_some_and(char::is_alphanumeric) {
        return None;
    }

    // Suppress quote pairing directly after an alphanumeric character (e.g. `don't`).
    if matches!(typed, '\'' | '"') && prev_char.is_some_and(char::is_alphanumeric) {
        return None;
    }

    let mut insert_text = String::with_capacity(typed.len_utf8() + closer.len_utf8());
    insert_text.push(typed);
    insert_text.push(closer);

    Some(AutoPairEdit {
        insert_text,
        cursor_back_chars: 1,
        skip_existing_closer: false,
    })
}

/// Returns `true` when backspace at `cursor_byte` sits directly between an empty auto-pair
/// (`()`, `[]`, `{}`, `""`, `''`, `` `` ``, or `$$`).
#[must_use]
pub fn should_delete_empty_pair(text: &str, cursor_byte: usize) -> bool {
    if cursor_byte == 0 || cursor_byte >= text.len() || !text.is_char_boundary(cursor_byte) {
        return false;
    }
    let Some(prev) = text[..cursor_byte].chars().next_back() else {
        return false;
    };
    let Some(next) = text[cursor_byte..].chars().next() else {
        return false;
    };
    auto_pair_closer_for(prev) == Some(next)
}

const fn auto_pair_closer_for(opener: char) -> Option<char> {
    match opener {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        '$' => Some('$'),
        _ => None,
    }
}

const fn is_auto_pair_closer(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}' | '"' | '\'' | '`' | '$')
}

// ============================================================================
// 2. Universal Surround
// ============================================================================

/// Returns the `(open, close)` delimiter pair associated with `ch`.
///
/// Maps brackets (`()`, `[]`, `{}`, `<>`) from either side to their canonical pair, and symmetric
/// delimiters (`"`, `'`, `` ` ``, `$`, `*`, `_`) to themselves.
#[must_use]
pub const fn surround_pair_for(ch: char) -> Option<(&'static str, &'static str)> {
    match ch {
        '(' | ')' => Some(("(", ")")),
        '[' | ']' => Some(("[", "]")),
        '{' | '}' => Some(("{", "}")),
        '<' | '>' => Some(("<", ">")),
        '"' => Some(("\"", "\"")),
        '\'' => Some(("'", "'")),
        '`' => Some(("`", "`")),
        '$' => Some(("$", "$")),
        '*' => Some(("*", "*")),
        '_' => Some(("_", "_")),
        _ => None,
    }
}

/// Wraps `byte_range` in `text` with the delimiter pair for `delimiter`.
///
/// Returns the updated string along with the adjusted inner byte range covering the original
/// selection. Returns `None` if `delimiter` is unrecognized or `byte_range` is out of bounds or
/// does not fall on valid UTF-8 character boundaries.
#[must_use]
pub fn add_surround(
    text: &str,
    byte_range: Range<usize>,
    delimiter: char,
) -> Option<(String, Range<usize>)> {
    let (open, close) = surround_pair_for(delimiter)?;
    if byte_range.start > byte_range.end
        || byte_range.end > text.len()
        || !text.is_char_boundary(byte_range.start)
        || !text.is_char_boundary(byte_range.end)
    {
        return None;
    }

    let mut out = String::with_capacity(text.len() + open.len() + close.len());
    out.push_str(&text[..byte_range.start]);
    out.push_str(open);
    out.push_str(&text[byte_range.start..byte_range.end]);
    out.push_str(close);
    out.push_str(&text[byte_range.end..]);

    let inner_start = byte_range.start + open.len();
    let inner_end = byte_range.end + open.len();
    Some((out, inner_start..inner_end))
}

/// Deletes the innermost `delimiter` pair enclosing `cursor_byte` in `text`.
///
/// Returns the updated string and the adjusted cursor byte offset. Returns `None` if `delimiter`
/// is unrecognized or `cursor_byte` is not enclosed by a matching pair.
#[must_use]
pub fn delete_surround(text: &str, cursor_byte: usize, delimiter: char) -> Option<(String, usize)> {
    let (open, close) = surround_pair_for(delimiter)?;
    let cursor = floor_char_boundary(text, cursor_byte);
    let (open_pos, close_pos) = find_enclosing_pair(text, cursor, open, close)?;

    let mut out = String::with_capacity(text.len().saturating_sub(open.len() + close.len()));
    out.push_str(&text[..open_pos]);
    out.push_str(&text[open_pos + open.len()..close_pos]);
    out.push_str(&text[close_pos + close.len()..]);

    let new_cursor = if cursor <= open_pos {
        open_pos
    } else {
        cursor.saturating_sub(open.len()).min(out.len())
    };
    Some((out, new_cursor))
}

/// Replaces the innermost `old_delim` pair enclosing `cursor_byte` with the pair for `new_delim`.
///
/// Returns the updated string and the adjusted cursor byte offset. Returns `None` if either
/// delimiter is unrecognized or `cursor_byte` is not enclosed by a matching `old_delim` pair.
#[must_use]
pub fn replace_surround(
    text: &str,
    cursor_byte: usize,
    old_delim: char,
    new_delim: char,
) -> Option<(String, usize)> {
    let (old_open, old_close) = surround_pair_for(old_delim)?;
    let (new_open, new_close) = surround_pair_for(new_delim)?;
    let cursor = floor_char_boundary(text, cursor_byte);
    let (open_pos, close_pos) = find_enclosing_pair(text, cursor, old_open, old_close)?;

    let capacity = text
        .len()
        .saturating_sub(old_open.len() + old_close.len())
        .saturating_add(new_open.len() + new_close.len());
    let mut out = String::with_capacity(capacity);
    out.push_str(&text[..open_pos]);
    out.push_str(new_open);
    out.push_str(&text[open_pos + old_open.len()..close_pos]);
    out.push_str(new_close);
    out.push_str(&text[close_pos + old_close.len()..]);

    let new_cursor = if cursor <= open_pos {
        open_pos
    } else {
        cursor
            .saturating_sub(old_open.len())
            .saturating_add(new_open.len())
            .min(out.len())
    };
    Some((out, new_cursor))
}

// ============================================================================
// 3. Smart Text Objects
// ============================================================================

/// Resolves a smart delimiter text object around or inside `delimiter` at `cursor_byte`.
///
/// Finds the innermost enclosing pair containing `cursor_byte` (supporting arbitrary nesting for
/// `()`, `[]`, `{}`, `<>`). When `cursor_byte` is not inside a matching pair, searches forward on
/// the same line for the next matching pair.
///
/// Returns the outer byte range (including both delimiters) when `around` is `true`, or the inner
/// byte range (excluding delimiters) when `around` is `false`.
#[must_use]
pub fn find_delimiter_text_object(
    text: &str,
    cursor_byte: usize,
    delimiter: char,
    around: bool,
) -> Option<Range<usize>> {
    let (open, close) = surround_pair_for(delimiter)?;
    let cursor = floor_char_boundary(text, cursor_byte);

    let (open_pos, close_pos) =
        if let Some(enclosing) = find_enclosing_pair(text, cursor, open, close) {
            enclosing
        } else {
            find_next_pair_on_line(text, cursor, open, close)?
        };

    if around {
        Some(open_pos..(close_pos + close.len()))
    } else {
        Some((open_pos + open.len())..close_pos)
    }
}

// ============================================================================
// Internal Pair-Matching Helpers
// ============================================================================

/// Snaps `byte` to the largest valid UTF-8 char boundary in `text` that is `<= byte`.
fn floor_char_boundary(text: &str, byte: usize) -> usize {
    let mut idx = byte.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Returns `(line_start, line_end)` byte offsets of the line containing `cursor` (excluding `\n`).
fn current_line_bounds(text: &str, cursor: usize) -> (usize, usize) {
    let line_start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cursor..]
        .find('\n')
        .map_or(text.len(), |off| cursor + off);
    (line_start, line_end)
}

/// Collects all matched `(open_byte, close_byte)` pairs for asymmetric delimiters across `text`.
fn collect_asymmetric_pairs(text: &str, open_ch: char, close_ch: char) -> Vec<(usize, usize)> {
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
    pairs
}

/// Collects matched `(open_byte, close_byte)` pairs for a symmetric delimiter on `cursor`'s line.
///
/// For `"` and `'`, backslash-escaped occurrences (preceded by an odd number of backslashes) are
/// skipped.
fn collect_symmetric_pairs_on_line(
    text: &str,
    cursor: usize,
    delim_ch: char,
) -> Vec<(usize, usize)> {
    let (line_start, line_end) = current_line_bounds(text, cursor);
    let line = text[line_start..line_end]
        .strip_suffix('\r')
        .unwrap_or(&text[line_start..line_end]);
    let respect_escapes = matches!(delim_ch, '"' | '\'');

    let mut positions = Vec::new();
    let mut escaped = false;
    for (rel_idx, ch) in line.char_indices() {
        if respect_escapes {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
        }
        if ch == delim_ch {
            positions.push(line_start + rel_idx);
        }
    }

    positions
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[open, close]| (open, close))
        .collect()
}

/// Finds the innermost matched pair `(open_pos, close_pos)` enclosing `cursor`.
fn find_enclosing_pair(
    text: &str,
    cursor: usize,
    open: &str,
    close: &str,
) -> Option<(usize, usize)> {
    let open_ch = open.chars().next()?;
    let close_ch = close.chars().next()?;

    let pairs = if open_ch == close_ch {
        collect_symmetric_pairs_on_line(text, cursor, open_ch)
    } else {
        collect_asymmetric_pairs(text, open_ch, close_ch)
    };

    pairs
        .into_iter()
        .filter(|&(o, c)| o <= cursor && cursor < c + close.len())
        .min_by_key(|&(o, c)| c - o)
}

/// Finds the nearest matched pair whose opening delimiter starts at or after `cursor` on the same
/// line.
fn find_next_pair_on_line(
    text: &str,
    cursor: usize,
    open: &str,
    close: &str,
) -> Option<(usize, usize)> {
    let open_ch = open.chars().next()?;
    let close_ch = close.chars().next()?;
    let (_, line_end) = current_line_bounds(text, cursor);

    let pairs = if open_ch == close_ch {
        collect_symmetric_pairs_on_line(text, cursor, open_ch)
    } else {
        collect_asymmetric_pairs(text, open_ch, close_ch)
    };

    pairs
        .into_iter()
        .filter(|&(o, _)| o >= cursor && o < line_end)
        .min_by_key(|&(o, c)| (o, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ========================================================================
    // Auto-Pairs
    // ========================================================================

    #[test]
    fn auto_pair_opens_all_supported_delimiters() {
        for (opener, expected) in [
            ('(', "()"),
            ('[', "[]"),
            ('{', "{}"),
            ('"', "\"\""),
            ('\'', "''"),
            ('`', "``"),
            ('$', "$$"),
        ] {
            let edit = try_auto_pair_char("", 0, opener).expect("should auto-pair");
            assert_eq!(edit.insert_text, expected, "opener `{opener}`");
            assert_eq!(edit.cursor_back_chars, 1);
            assert!(!edit.skip_existing_closer);
        }

        // Unsupported characters return None.
        assert!(try_auto_pair_char("", 0, 'a').is_none());
        assert!(try_auto_pair_char("", 0, ')').is_none());
        assert!(try_auto_pair_char("", 0, '<').is_none());
    }

    #[test]
    fn auto_pair_skips_over_existing_closing_delimiters() {
        for (text, cursor, typed) in [
            ("()", 1, ')'),
            ("[]", 1, ']'),
            ("{}", 1, '}'),
            ("\"hello\"", 6, '"'),
            ("'x'", 2, '\''),
            ("`code`", 5, '`'),
            ("$x+y$", 4, '$'),
        ] {
            let edit = try_auto_pair_char(text, cursor, typed).expect("should skip closer");
            assert!(edit.skip_existing_closer, "text `{text}` typed `{typed}`");
            assert!(edit.insert_text.is_empty());
            assert_eq!(edit.cursor_back_chars, 0);
        }
    }

    #[test]
    fn auto_pair_suppresses_before_alnum_and_on_contractions() {
        // Suppress opening delimiter directly before an alphanumeric character.
        assert!(try_auto_pair_char("foo", 0, '(').is_none());
        assert!(try_auto_pair_char("foo", 0, '[').is_none());
        assert!(try_auto_pair_char("foo", 0, '{').is_none());
        assert!(try_auto_pair_char("foo", 0, '"').is_none());
        assert!(try_auto_pair_char("foo", 0, '\'').is_none());
        assert!(try_auto_pair_char("foo", 0, '`').is_none());
        assert!(try_auto_pair_char("foo", 0, '$').is_none());

        // Allow opening bracket right after alphanumeric (function calls like `foo()`).
        let call = try_auto_pair_char("foo", 3, '(').expect("foo() should pair");
        assert_eq!(call.insert_text, "()");

        // Allow opening bracket right before closing bracket or whitespace.
        let nested = try_auto_pair_char("()", 1, '(').expect("(()) should pair");
        assert_eq!(nested.insert_text, "()");

        // Suppress quote pairing in contractions like `don't` or after alnum (`word"`).
        assert!(try_auto_pair_char("don", 3, '\'').is_none());
        assert!(try_auto_pair_char("word", 4, '"').is_none());
        // Unicode alphanumeric before quote is also suppressed.
        let french = "l";
        assert!(try_auto_pair_char(french, french.len(), '\'').is_none());
        let accented = "café";
        assert!(try_auto_pair_char(accented, accented.len(), '\'').is_none());

        // Quotes after whitespace or punctuation still pair.
        assert_eq!(
            try_auto_pair_char("let x = ", 8, '"').unwrap().insert_text,
            "\"\""
        );
        assert_eq!(try_auto_pair_char("(", 1, '\'').unwrap().insert_text, "''");
    }

    #[test]
    fn should_delete_empty_pair_detects_all_pairs_and_unicode() {
        for pair in ["()", "[]", "{}", "\"\"", "''", "``", "$$"] {
            assert!(should_delete_empty_pair(pair, 1), "empty pair `{pair}`");
            assert!(!should_delete_empty_pair(pair, 0));
            assert!(!should_delete_empty_pair(pair, 2));
        }

        // Non-empty pair or mismatched delimiters return false.
        assert!(!should_delete_empty_pair("(a)", 1));
        assert!(!should_delete_empty_pair("(]", 1));
        assert!(!should_delete_empty_pair("", 0));

        // Works accurately around multi-byte UTF-8 characters.
        let unicode = "🚀()日";
        let mid = "🚀(".len();
        assert!(should_delete_empty_pair(unicode, mid));
        // Mid-UTF-8-codepoint offset safely returns false without panicking.
        assert!(!should_delete_empty_pair(unicode, 1));
    }

    // ========================================================================
    // Universal Surround
    // ========================================================================

    #[test]
    fn surround_pair_for_maps_all_delimiters() {
        assert_eq!(surround_pair_for('('), Some(("(", ")")));
        assert_eq!(surround_pair_for(')'), Some(("(", ")")));
        assert_eq!(surround_pair_for('['), Some(("[", "]")));
        assert_eq!(surround_pair_for(']'), Some(("[", "]")));
        assert_eq!(surround_pair_for('{'), Some(("{", "}")));
        assert_eq!(surround_pair_for('}'), Some(("{", "}")));
        assert_eq!(surround_pair_for('<'), Some(("<", ">")));
        assert_eq!(surround_pair_for('>'), Some(("<", ">")));
        assert_eq!(surround_pair_for('"'), Some(("\"", "\"")));
        assert_eq!(surround_pair_for('\''), Some(("'", "'")));
        assert_eq!(surround_pair_for('`'), Some(("`", "`")));
        assert_eq!(surround_pair_for('$'), Some(("$", "$")));
        assert_eq!(surround_pair_for('*'), Some(("*", "*")));
        assert_eq!(surround_pair_for('_'), Some(("_", "_")));
        assert_eq!(surround_pair_for('x'), None);
    }

    #[test]
    fn add_surround_wraps_ascii_and_unicode_spans() {
        let (out, range) = add_surround("hello world", 6..11, '(').unwrap();
        assert_eq!(out, "hello (world)");
        assert_eq!(&out[range], "world");

        // Closing bracket alias also maps to canonical pair.
        let (out, range) = add_surround("x + y", 0..5, ']').unwrap();
        assert_eq!(out, "[x + y]");
        assert_eq!(&out[range], "x + y");

        // Multi-byte UTF-8 span.
        let text = "é 🚀日本語 Ω";
        let start = "é ".len();
        let end = start + "🚀日本語".len();
        let (out, range) = add_surround(text, start..end, '*').unwrap();
        assert_eq!(out, "é *🚀日本語* Ω");
        assert_eq!(&out[range], "🚀日本語");

        // Invalid range or delimiter returns None.
        assert!(add_surround("hello", Range { start: 4, end: 2 }, '(').is_none());
        assert!(add_surround("hello", 0..99, '(').is_none());
        assert!(add_surround("🚀", 1..4, '(').is_none());
        assert!(add_surround("hello", 0..5, '?').is_none());
    }

    #[test]
    fn delete_surround_handles_nesting_quotes_and_cursor_tracking() {
        // Nested parentheses: deletes innermost pair when inside inner, outer when outside inner.
        let nested = "a(b(c)d)e";
        let (out, cur) = delete_surround(nested, 4, '(').unwrap();
        assert_eq!(out, "a(bcd)e");
        assert_eq!(cur, 3);
        assert_eq!(&out[cur..cur + 1], "c");

        let (out, cur) = delete_surround(nested, 2, ')').unwrap();
        assert_eq!(out, "ab(c)de");
        assert_eq!(cur, 1);
        assert_eq!(&out[cur..cur + 1], "b");

        // Cursor sitting directly on opening delimiter lands on first inner char.
        let (out, cur) = delete_surround("(hello)", 0, '(').unwrap();
        assert_eq!(out, "hello");
        assert_eq!(cur, 0);

        // Escaped quotes inside a double-quoted string are preserved.
        let escaped = r#"say "he said \"hi\"""#;
        let cur_inside = escaped.find("said").unwrap();
        let (out, _) = delete_surround(escaped, cur_inside, '"').unwrap();
        assert_eq!(out, r#"say he said \"hi\""#);

        // Multi-byte UTF-8 cursor tracking.
        let utf8 = "é(🚀日本語)Ω";
        let cur_jp = utf8.find('日').unwrap();
        let (out, new_cur) = delete_surround(utf8, cur_jp, '(').unwrap();
        assert_eq!(out, "é🚀日本語Ω");
        assert_eq!(&out[new_cur..new_cur + '日'.len_utf8()], "日");

        // Cursor outside any pair returns None.
        assert!(delete_surround("foo (bar)", 0, '(').is_none());
    }

    #[test]
    fn replace_surround_swaps_delimiters_and_preserves_nesting_and_unicode() {
        let (out, cur) = replace_surround("let v = (1, 2);", 10, '(', '[').unwrap();
        assert_eq!(out, "let v = [1, 2];");
        assert_eq!(cur, 10);

        // Replace nested inner `<...>` with `{...}` without touching outer `<...>`.
        let generics = "Map<Vec<String>>";
        let cur_str = generics.find("String").unwrap();
        let (out, new_cur) = replace_surround(generics, cur_str, '<', '{').unwrap();
        assert_eq!(out, "Map<Vec{String}>");
        assert_eq!(&out[new_cur..new_cur + 6], "String");

        // Replace Markdown emphasis `*...*` with `_..._` on Unicode text.
        let md = "see *café 🚀* now";
        let cur_cafe = md.find("café").unwrap();
        let (out, new_cur) = replace_surround(md, cur_cafe, '*', '_').unwrap();
        assert_eq!(out, "see _café 🚀_ now");
        assert!(out[new_cur..].starts_with("café"));

        // Replace quotes with Typst math `$...$`.
        let (out, _) = replace_surround("val = \"x+1\"", 8, '"', '$').unwrap();
        assert_eq!(out, "val = $x+1$");

        // Fails cleanly when cursor is outside or delimiter is invalid.
        assert!(replace_surround("foo (bar)", 0, '(', '[').is_none());
        assert!(replace_surround("(bar)", 2, '(', '?').is_none());
    }

    // ========================================================================
    // Smart Text Objects
    // ========================================================================

    #[test]
    fn delimiter_text_object_nested_enclosing_inner_and_around() {
        let text = "outer(mid(inner)tail)";
        let cur_inner = text.find("inner").unwrap() + 2;
        let cur_tail = text.find("tail").unwrap();

        let inner_only = find_delimiter_text_object(text, cur_inner, '(', false).unwrap();
        assert_eq!(&text[inner_only], "inner");

        let around_inner = find_delimiter_text_object(text, cur_inner, ')', true).unwrap();
        assert_eq!(&text[around_inner], "(inner)");

        let inner_outer = find_delimiter_text_object(text, cur_tail, '(', false).unwrap();
        assert_eq!(&text[inner_outer], "mid(inner)tail");

        let around_outer = find_delimiter_text_object(text, cur_tail, '(', true).unwrap();
        assert_eq!(&text[around_outer], "(mid(inner)tail)");
    }

    #[test]
    fn delimiter_text_object_next_object_on_same_line() {
        let text = "let x = foo(alpha) + bar(beta);\nlet y = (next_line);";

        // Cursor before first `(alpha)` jumps forward on the same line to `(alpha)`.
        let r_in = find_delimiter_text_object(text, 0, '(', false).unwrap();
        assert_eq!(&text[r_in], "alpha");
        let r_ar = find_delimiter_text_object(text, 0, '(', true).unwrap();
        assert_eq!(&text[r_ar], "(alpha)");

        // Cursor between `(alpha)` and `(beta)` jumps forward to `(beta)`.
        let cur_plus = text.find('+').unwrap();
        let r_beta = find_delimiter_text_object(text, cur_plus, '(', false).unwrap();
        assert_eq!(&text[r_beta], "beta");

        // Cursor after `(beta)` on line 0 does NOT jump onto line 1 (`(next_line)`).
        let cur_semi = text.find(';').unwrap();
        assert!(find_delimiter_text_object(text, cur_semi, '(', false).is_none());

        // Same-line next-object works for quotes and symmetric delimiters too.
        let quotes = "a = \"one\" + \"two\"\n\"three\"";
        assert_eq!(
            &quotes[find_delimiter_text_object(quotes, 0, '"', false).unwrap()],
            "one"
        );
        let cur_q_plus = quotes.find('+').unwrap();
        assert_eq!(
            &quotes[find_delimiter_text_object(quotes, cur_q_plus, '"', true).unwrap()],
            "\"two\""
        );
        let end_line0 = quotes.find('\n').unwrap();
        assert!(find_delimiter_text_object(quotes, end_line0, '"', false).is_none());
    }

    #[test]
    fn delimiter_text_object_multiline_block_and_unicode() {
        let text = "fn main() {\n    let msg = \"🚀 привет\";\n}";
        let cur_let = text.find("let").unwrap();

        let inner_block = find_delimiter_text_object(text, cur_let, '{', false).unwrap();
        assert_eq!(&text[inner_block], "\n    let msg = \"🚀 привет\";\n");

        let around_block = find_delimiter_text_object(text, cur_let, '}', true).unwrap();
        assert_eq!(&text[around_block], "{\n    let msg = \"🚀 привет\";\n}");

        let inner_str = find_delimiter_text_object(text, cur_let, '"', false).unwrap();
        assert_eq!(&text[inner_str], "🚀 привет");

        // Mid-UTF-8 cursor byte is safely floored to a valid boundary.
        let rocket_byte = text.find('🚀').unwrap();
        let inner_from_mid = find_delimiter_text_object(text, rocket_byte + 2, '"', false).unwrap();
        assert_eq!(&text[inner_from_mid], "🚀 привет");
    }
}
