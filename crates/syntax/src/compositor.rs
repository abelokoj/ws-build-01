//! Layered highlight compositor combining base lexer spans (`pygments-rs` / Tree-sitter),
//! LSP semantic tokens, rainbow brackets, and inline color literal swatches.

use std::collections::BinaryHeap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

/// Canonical syntax token classification used across Ecclesia themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SyntaxStyleKind {
    /// Language keyword (`fn`, `let`, `if`, `return`, `#set`).
    Keyword,
    /// Type or class identifier.
    Type,
    /// Function or method name.
    Function,
    /// Variable or parameter identifier.
    Variable,
    /// Constant or enum variant.
    Constant,
    /// String or character literal.
    String,
    /// Numeric literal.
    Number,
    /// Comment or doc-comment.
    Comment,
    /// Operator or punctuation.
    Operator,
    /// Macro, attribute, or decorator.
    Attribute,
    /// Markup heading (Markdown/Typst).
    Heading,
    /// Typst/LaTeX math mode span.
    Math,
    /// Rainbow bracket nesting level `0..=5`.
    RainbowBracket(u8),
    /// Unmatched / invalid bracket.
    BracketError,
    /// User mark / highlight style token `1..=5`.
    UserMark(u8),
    /// Plain text.
    Plain,
}

/// LSP semantic token kind mapped onto [`SyntaxStyleKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SemanticTokenKind {
    /// Namespace or module.
    Namespace,
    /// Class, struct, or enum.
    Type,
    /// Interface or trait.
    Interface,
    /// Function or method.
    Function,
    /// Macro invocation.
    Macro,
    /// Parameter or local variable.
    Variable,
    /// Constant or static.
    Constant,
    /// Property or struct field.
    Property,
    /// Keyword.
    Keyword,
    /// Comment.
    Comment,
    /// String literal.
    String,
    /// Number literal.
    Number,
}

impl SemanticTokenKind {
    /// Maps an LSP semantic token kind to a canonical [`SyntaxStyleKind`].
    #[must_use]
    pub const fn to_style(self) -> SyntaxStyleKind {
        match self {
            Self::Namespace | Self::Type | Self::Interface => SyntaxStyleKind::Type,
            Self::Function => SyntaxStyleKind::Function,
            Self::Macro => SyntaxStyleKind::Attribute,
            Self::Variable | Self::Property => SyntaxStyleKind::Variable,
            Self::Constant => SyntaxStyleKind::Constant,
            Self::Keyword => SyntaxStyleKind::Keyword,
            Self::Comment => SyntaxStyleKind::Comment,
            Self::String => SyntaxStyleKind::String,
            Self::Number => SyntaxStyleKind::Number,
        }
    }
}

/// Optional semantic modifiers (bold, italic, deprecated, readonly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SemanticModifier {
    /// Token is a declaration site.
    pub declaration: bool,
    /// Token is readonly / immutable.
    pub readonly: bool,
    /// Token is deprecated (rendered with strikethrough).
    pub deprecated: bool,
    /// Token is mutable (e.g. `mut` binding in Rust).
    pub mutable: bool,
}

/// Priority layer for span composition. Higher values win on overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum HighlightLayer {
    /// Base lexical highlighting (`pygments-rs` or Tree-sitter).
    Base = 0,
    /// LSP semantic token refinement.
    Semantic = 1,
    /// Rainbow bracket pair highlight.
    Rainbow = 2,
    /// User style-token mark or search highlight.
    UserOverlay = 3,
}

/// A single styled byte range in a line or buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightSpan {
    /// Byte range relative to the source slice.
    pub range: Range<usize>,
    /// Visual style kind.
    pub kind: SyntaxStyleKind,
    /// Layer priority.
    pub layer: HighlightLayer,
    /// Optional semantic modifiers.
    pub modifiers: SemanticModifier,
}

/// Composes multiple overlapping highlight layers into a sorted, non-overlapping list of spans
/// where higher-[`HighlightLayer`] spans cleanly split and override lower-layer spans.
#[must_use]
pub fn compose_highlights(mut spans: Vec<HighlightSpan>) -> Vec<HighlightSpan> {
    spans.retain(|s| s.range.start < s.range.end);
    if spans.is_empty() {
        return Vec::new();
    }

    // O(S log S) sweep-line over sorted start/end events using a lazy-deletion max-heap keyed by
    // `(layer, insertion_index)` so higher layers win and ties break by last inserted.
    let mut events: Vec<(usize, bool, usize)> = Vec::with_capacity(spans.len() * 2);
    for (idx, span) in spans.iter().enumerate() {
        events.push((span.range.start, true, idx));
        events.push((span.range.end, false, idx));
    }
    events.sort_unstable_by_key(|&(pos, _, _)| pos);

    let mut active = vec![false; spans.len()];
    let mut heap: BinaryHeap<(HighlightLayer, usize)> = BinaryHeap::with_capacity(spans.len());
    let mut out: Vec<HighlightSpan> = Vec::with_capacity(spans.len());

    let mut i = 0_usize;
    while i < events.len() {
        let pos = events[i].0;
        while i < events.len() && events[i].0 == pos {
            let (_, is_start, idx) = events[i];
            if is_start {
                active[idx] = true;
                heap.push((spans[idx].layer, idx));
            } else {
                active[idx] = false;
            }
            i += 1;
        }
        if i >= events.len() {
            break;
        }
        let next_pos = events[i].0;
        if pos >= next_pos {
            continue;
        }

        while let Some(&(_, top_idx)) = heap.peek() {
            if active[top_idx] {
                break;
            }
            heap.pop();
        }

        if let Some(&(_, win_idx)) = heap.peek() {
            let w = &spans[win_idx];
            if let Some(prev) = out.last_mut()
                && prev.range.end == pos
                && prev.kind == w.kind
                && prev.layer == w.layer
                && prev.modifiers == w.modifiers
            {
                prev.range.end = next_pos;
                continue;
            }
            out.push(HighlightSpan {
                range: pos..next_pos,
                kind: w.kind,
                layer: w.layer,
                modifiers: w.modifiers,
            });
        }
    }
    out
}

/// A matched or unmatched bracket token for rainbow bracket rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BracketMatch {
    /// Byte offset of the bracket character.
    pub offset: usize,
    /// Bracket character (`(`, `)`, `[`, `]`, `{`, `}`).
    pub ch: char,
    /// Nesting depth (`0..6` repeating) or `None` if unmatched.
    pub depth: Option<u8>,
    /// Byte offset of the matching counterpart, if balanced.
    pub partner: Option<usize>,
}

/// Scans `text` (skipping strings, char literals, `//` and `/* */` comments, and Rust lifetimes)
/// and returns rainbow bracket highlights.
#[must_use]
pub fn find_rainbow_brackets(text: &str) -> Vec<BracketMatch> {
    let mut stack: Vec<(usize, char, usize)> = Vec::new();
    let mut results: Vec<BracketMatch> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0_usize;

    while i < bytes.len() {
        // Line comment `// ... \n`
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment `/* ... */`
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Double-quoted string literal `"..."`
        if bytes[i] == b'"' {
            i += 1;
            let mut escaped = false;
            while i < bytes.len() {
                if escaped {
                    escaped = false;
                } else if bytes[i] == b'\\' {
                    escaped = true;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Single quote: distinguish char literals (`'x'`, `'\n'`, `'\''`), single-quoted strings,
        // and Rust lifetimes/labels (`'a`, `'static`, `'_`).
        if bytes[i] == b'\'' {
            i = skip_single_quote_or_lifetime(text, i);
            continue;
        }

        let offset = i;
        match bytes[i] {
            b'(' | b'[' | b'{' => {
                let ch = char::from(bytes[i]);
                let depth = (stack.len() % 6) as u8;
                let idx = results.len();
                stack.push((offset, ch, idx));
                results.push(BracketMatch {
                    offset,
                    ch,
                    depth: Some(depth),
                    partner: None,
                });
                i += 1;
            }
            b')' | b']' | b'}' => {
                let ch = char::from(bytes[i]);
                let expected = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if let Some((open_off, open_ch, open_idx)) = stack.last().copied()
                    && open_ch == expected
                {
                    stack.pop();
                    let depth = (stack.len() % 6) as u8;
                    results[open_idx].partner = Some(offset);
                    results.push(BracketMatch {
                        offset,
                        ch,
                        depth: Some(depth),
                        partner: Some(open_off),
                    });
                } else {
                    results.push(BracketMatch {
                        offset,
                        ch,
                        depth: None,
                        partner: None,
                    });
                }
                i += 1;
            }
            _ => {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }

    // Any remaining unclosed brackets become bracket errors.
    for (_, _, open_idx) in stack {
        results[open_idx].depth = None;
    }

    results
}

fn skip_single_quote_or_lifetime(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() {
        return i;
    }
    // Escaped char literal: `'\n'`, `'\''`, `'\\'`, `'\x28'`, `'\u{28}'`
    if bytes[i] == b'\\' {
        i += 1;
        if i < bytes.len() {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        let limit = (start + 16).min(bytes.len());
        while i < limit {
            if bytes[i] == b'\'' {
                return i + 1;
            }
            if bytes[i] == b'\n' {
                return i;
            }
            i += 1;
        }
        return start + 1;
    }
    if bytes[i] == b'\'' {
        return i + 1;
    }
    if let Some(ch) = text[i..].chars().next() {
        let after_ch = i + ch.len_utf8();
        // Single-char literal: `'x'`, `'('`, `'世'`
        if ch != '\n' && bytes.get(after_ch) == Some(&b'\'') {
            return after_ch + 1;
        }
        // Rust lifetime or label (`'a`, `'static`, `'_`) vs single-quoted identifier string (`'foo'`).
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut j = after_ch;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if bytes.get(j) == Some(&b'\'') {
                return j + 1;
            }
            return j;
        }
    }
    // Single-quoted string closed on the same line (JS/Python style, e.g. `'(hello)'`).
    let mut j = i;
    let mut escaped = false;
    while j < bytes.len() {
        if bytes[j] == b'\n' {
            return i;
        }
        if escaped {
            escaped = false;
        } else if bytes[j] == b'\\' {
            escaped = true;
        } else if bytes[j] == b'\'' {
            return j + 1;
        }
        j += 1;
    }
    i
}

/// A parsed inline color literal for color swatch gutters/inline badges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorLiteral {
    /// Byte range of the color literal in source text.
    pub range: Range<usize>,
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`).
    pub a: u8,
}

/// Detects `#RGB`, `#RRGGBB`, and `#RRGGBBAA` hex color literals in `text`.
#[must_use]
pub fn detect_color_literals(text: &str) -> Vec<ColorLiteral> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'#' {
            let preceded_by_ident = text[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            let start = i;
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            let hex_len = j - (i + 1);
            let followed_by_ident = text[j..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !preceded_by_ident && !followed_by_ident && matches!(hex_len, 3 | 6 | 8) {
                let hex = &text[i + 1..j];
                if let Some((r, g, b, a)) = parse_hex_color(hex) {
                    out.push(ColorLiteral {
                        range: start..j,
                        r,
                        g,
                        b,
                        a,
                    });
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn parse_hex_color(hex: &str) -> Option<(u8, u8, u8, u8)> {
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some((r, g, b, 255))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b, 255))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some((r, g, b, a))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compositor_overrides_base_with_semantic_and_user_marks() {
        let base = HighlightSpan {
            range: 0..10,
            kind: SyntaxStyleKind::Variable,
            layer: HighlightLayer::Base,
            modifiers: SemanticModifier::default(),
        };
        let semantic = HighlightSpan {
            range: 3..7,
            kind: SemanticTokenKind::Function.to_style(),
            layer: HighlightLayer::Semantic,
            modifiers: SemanticModifier {
                readonly: true,
                ..Default::default()
            },
        };
        let composed = compose_highlights(vec![base, semantic]);
        assert_eq!(composed.len(), 3);
        assert_eq!(composed[0].range, 0..3);
        assert_eq!(composed[0].kind, SyntaxStyleKind::Variable);
        assert_eq!(composed[1].range, 3..7);
        assert_eq!(composed[1].kind, SyntaxStyleKind::Function);
        assert!(composed[1].modifiers.readonly);
        assert_eq!(composed[2].range, 7..10);
        assert_eq!(composed[2].kind, SyntaxStyleKind::Variable);
    }

    #[test]
    fn rainbow_brackets_balance_and_flag_errors() {
        let matches = find_rainbow_brackets("fn a(x: Vec<[u8; 4]>) { \"(\" } )");
        assert_eq!(matches.len(), 7);
        assert_eq!(matches[0].depth, Some(0));
        assert_eq!(matches[1].depth, Some(1));
        assert_eq!(matches[6].depth, None);
    }

    #[test]
    fn detects_hex_color_literals() {
        let colors = detect_color_literals("color: #f0a; bg: #1e293b; overlay: #ff00aa80;");
        assert_eq!(colors.len(), 3);
        assert_eq!((colors[0].r, colors[0].g, colors[0].b), (255, 0, 170));
        assert_eq!((colors[1].r, colors[1].g, colors[1].b), (30, 41, 59));
        assert_eq!(colors[2].a, 128);

        // Reject hex sequences attached to identifier characters or underscores.
        assert!(detect_color_literals("foo#fff #abc_def id#1e293b _#123456").is_empty());
    }

    #[test]
    fn rainbow_brackets_skip_comments_and_distinguish_lifetimes_from_char_literals() {
        let src = concat!(
            "fn borrow<'a>(x: &'a str, y: &'static [u8]) {\n",
            "    // ( unmatched in line comment\n",
            "    /* [ unmatched in block comment */\n",
            "    let a = '(';\n",
            "    let b = '\\n';\n",
            "    let c = '\\'';\n",
            "}\n",
        );
        let matches = find_rainbow_brackets(src);
        // Only real brackets: ( [ ] ) { } -> 6 balanced tokens, zero errors.
        assert_eq!(matches.len(), 6);
        assert!(
            matches
                .iter()
                .all(|m| m.depth.is_some() && m.partner.is_some())
        );
    }

    #[test]
    fn compose_highlights_breaks_same_layer_ties_by_last_inserted_and_merges_adjacent() {
        let s1 = HighlightSpan {
            range: 0..10,
            kind: SyntaxStyleKind::Variable,
            layer: HighlightLayer::Base,
            modifiers: SemanticModifier::default(),
        };
        let s2 = HighlightSpan {
            range: 2..6,
            kind: SyntaxStyleKind::Keyword,
            layer: HighlightLayer::Base,
            modifiers: SemanticModifier::default(),
        };
        let s3 = HighlightSpan {
            range: 6..8,
            kind: SyntaxStyleKind::Keyword,
            layer: HighlightLayer::Base,
            modifiers: SemanticModifier::default(),
        };
        let composed = compose_highlights(vec![s1, s2, s3]);
        assert_eq!(composed.len(), 3);
        assert_eq!(composed[0].range, 0..2);
        assert_eq!(composed[0].kind, SyntaxStyleKind::Variable);
        assert_eq!(composed[1].range, 2..8);
        assert_eq!(composed[1].kind, SyntaxStyleKind::Keyword);
        assert_eq!(composed[2].range, 8..10);
        assert_eq!(composed[2].kind, SyntaxStyleKind::Variable);
    }
}
