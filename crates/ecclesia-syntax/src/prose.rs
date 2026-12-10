//! Syntax-aware prose word count and readability analytics for Typst, Markdown, LaTeX, HTML,
//! plain text, and source-code comments/docstrings.

use std::collections::HashSet;

use ecclesia_text::Rope;
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

/// Optional word-count target for writers, academics, and students.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordGoal {
    /// Target word count (must be `> 0` for percentage calculation).
    pub target_words: u64,
    /// Whether the goal tracks syntax-stripped prose words (`true`) or raw words (`false`).
    pub prose_only: bool,
}

/// Complete document & syntax-aware prose analytics snapshot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProseMetrics {
    /// Raw O(log N) word count from the buffer rope.
    pub raw_words: u64,
    /// Syntax-aware prose word count (markup/code/commands stripped).
    pub prose_words: u64,
    /// Total Unicode scalar values.
    pub chars: u64,
    /// Non-whitespace scalar values.
    pub chars_no_ws: u64,
    /// Unicode extended grapheme clusters.
    pub graphemes: u64,
    /// Line count.
    pub lines: u64,
    /// Paragraph count.
    pub paragraphs: u64,
    /// Estimated sentence count.
    pub sentences: u64,
    /// Distinct lowercase prose words.
    pub unique_words: u64,
    /// Estimated reading time in seconds (at 238 WPM).
    pub reading_seconds: u64,
    /// Estimated speaking time in seconds (at 130 WPM).
    pub speaking_seconds: u64,
    /// Flesch Reading Ease score (0..=100 clamped), or `None` if fewer than 5 words.
    pub flesch_reading_ease: Option<f32>,
    /// Goal completion percentage (`0.0..=100.0+`), if a [`WordGoal`] was provided.
    pub goal_percent: Option<f32>,
}

/// Computes raw and syntax-aware prose metrics for `rope` in `language`.
#[must_use]
pub fn analyze_prose(rope: &Rope, language: &str, goal: Option<WordGoal>) -> ProseMetrics {
    let summary = rope.summary();
    let full_text = rope.to_string_owned();
    let prose_text = extract_prose(&full_text, language);

    let mut prose_words = 0_u64;
    let mut syllables = 0_u64;
    let mut unique = HashSet::new();

    for word in prose_text.unicode_words() {
        prose_words += 1;
        syllables += estimate_syllables(word);
        unique.insert(word.to_lowercase());
    }

    let raw_words = summary.word_stats.words as u64;
    let sentences = count_sentences(&prose_text);
    let effective_words = if prose_words > 0 {
        prose_words
    } else {
        raw_words
    };

    let reading_seconds = if effective_words == 0 {
        0
    } else {
        ((effective_words as f64 / 238.0) * 60.0).ceil() as u64
    };
    let speaking_seconds = if effective_words == 0 {
        0
    } else {
        ((effective_words as f64 / 130.0) * 60.0).ceil() as u64
    };

    let flesch_reading_ease = if prose_words >= 5 && sentences >= 1 {
        let wps = prose_words as f64 / sentences as f64;
        let spw = syllables as f64 / prose_words as f64;
        let score = 206.835 - 1.015 * wps - 84.6 * spw;
        Some(score.clamp(0.0, 100.0) as f32)
    } else {
        None
    };

    let goal_percent = goal.and_then(|g| {
        if g.target_words == 0 {
            return None;
        }
        let current = if g.prose_only { prose_words } else { raw_words };
        Some(((current as f64 / g.target_words as f64) * 100.0) as f32)
    });

    ProseMetrics {
        raw_words,
        prose_words,
        chars: summary.chars as u64,
        chars_no_ws: summary.word_stats.chars_no_ws as u64,
        graphemes: summary.word_stats.graphemes as u64,
        lines: summary.lines as u64 + 1,
        paragraphs: summary.word_stats.paragraphs as u64,
        sentences,
        unique_words: unique.len() as u64,
        reading_seconds,
        speaking_seconds,
        flesch_reading_ease,
        goal_percent,
    }
}

/// Extracts human-readable prose from Typst, Markdown, LaTeX, HTML, or plain text.
#[must_use]
pub fn extract_prose(text: &str, language: &str) -> String {
    match language.to_ascii_lowercase().as_str() {
        "typst" | "typ" => strip_typst_markup(text),
        "markdown" | "md" | "mdx" => strip_markdown_markup(text),
        "latex" | "tex" => strip_latex_markup(text),
        "html" | "htm" | "xml" => strip_html_tags(text),
        _ => text.to_owned(),
    }
}

fn strip_typst_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_fence = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        // Skip pure directive lines like `#set page(...)`, `#import ...`, `#let ...`
        if trimmed.starts_with("#set ")
            || trimmed.starts_with("#show ")
            || trimmed.starts_with("#import ")
            || trimmed.starts_with("#include ")
            || trimmed.starts_with("#let ")
        {
            continue;
        }

        // Strip leading heading markers `=`, `==`, list markers `-`, `+`.
        let content = trimmed
            .trim_start_matches('=')
            .trim_start_matches(['-', '+'])
            .trim();

        // Scope inline math per line so an unclosed `$` does not swallow subsequent lines.
        let mut in_math = false;
        let mut chars = content.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\\'
                && let Some(&next) = chars.peek()
                && matches!(next, '$' | '\\' | '*' | '_' | '`')
            {
                chars.next();
                if !in_math {
                    out.push(next);
                }
                continue;
            }
            if ch == '$' {
                in_math = !in_math;
                out.push(' ');
                continue;
            }
            if in_math {
                continue;
            }
            if ch == '/' && chars.peek() == Some(&'/') {
                break;
            }
            if matches!(ch, '*' | '_' | '`') {
                continue;
            }
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

fn strip_markdown_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_fence = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start_matches(['-', '*', '+'])
            .trim();
        let mut chars = cleaned.chars().peekable();
        let mut in_inline_code = false;
        let mut prev_was_close_bracket = false;
        while let Some(ch) = chars.next() {
            if ch == '`' {
                in_inline_code = !in_inline_code;
                prev_was_close_bracket = false;
                continue;
            }
            if in_inline_code {
                continue;
            }
            if ch == '[' {
                prev_was_close_bracket = false;
                continue;
            }
            if ch == ']' {
                prev_was_close_bracket = true;
                continue;
            }
            // Skip markdown link target `(...)` only immediately following `]`.
            if ch == '(' && prev_was_close_bracket {
                prev_was_close_bracket = false;
                let mut depth = 1_usize;
                for next in chars.by_ref() {
                    if next == '(' {
                        depth += 1;
                    } else if next == ')' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                continue;
            }
            prev_was_close_bracket = false;
            if matches!(ch, '*' | '_' | '~') {
                continue;
            }
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

fn strip_latex_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            for next in chars.by_ref() {
                if next == '\n' {
                    out.push('\n');
                    break;
                }
            }
            continue;
        }
        if ch == '\\' {
            if chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                    chars.next();
                }
                out.push(' ');
            } else if let Some(escaped) = chars.next() {
                if matches!(escaped, '%' | '$' | '&' | '#' | '_') {
                    out.push(escaped);
                } else {
                    out.push(' ');
                }
            }
            continue;
        }
        if matches!(ch, '{' | '}' | '$') {
            out.push(' ');
            continue;
        }
        out.push(ch);
    }
    out
}

fn strip_html_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0_usize;

    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some(&next) = bytes.get(i + 1)
            && (next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?'))
        {
            out.push(' ');
            // HTML comment: `<!-- ... -->`
            if bytes[i..].starts_with(b"<!--") {
                if let Some(rel_end) = text[i + 4..].find("-->") {
                    i += 4 + rel_end + 3;
                } else {
                    break;
                }
                continue;
            }

            // Find the end of the tag `>`, skipping quoted attribute strings.
            let tag_start = i;
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            let after_tag = j + 1;

            // Check if this is an opening `<script ...>` or `<style ...>` tag (not self-closing).
            let self_closing = j > tag_start + 1 && bytes[j - 1] == b'/';
            if !self_closing && next.is_ascii_alphabetic() {
                let name_start = tag_start + 1;
                let mut name_end = name_start;
                while name_end < j && bytes[name_end].is_ascii_alphanumeric() {
                    name_end += 1;
                }
                let tag_name = &bytes[name_start..name_end];
                if tag_name.eq_ignore_ascii_case(b"script") {
                    i = find_closing_raw_tag(bytes, after_tag, b"script").unwrap_or(bytes.len());
                    continue;
                }
                if tag_name.eq_ignore_ascii_case(b"style") {
                    i = find_closing_raw_tag(bytes, after_tag, b"style").unwrap_or(bytes.len());
                    continue;
                }
            }

            i = after_tag;
            continue;
        }

        if let Some(ch) = text[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn find_closing_raw_tag(bytes: &[u8], from: usize, tag: &[u8]) -> Option<usize> {
    let mut pos = from;
    while pos + 2 + tag.len() < bytes.len() {
        if bytes[pos] == b'<'
            && bytes[pos + 1] == b'/'
            && bytes[pos + 2..pos + 2 + tag.len()].eq_ignore_ascii_case(tag)
        {
            let mut end = pos + 2 + tag.len();
            while end < bytes.len() && bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'>' {
                return Some(end + 1);
            }
        }
        pos += 1;
    }
    None
}

fn count_sentences(text: &str) -> u64 {
    let mut count = 0_u64;
    let mut saw_word = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            saw_word = true;
        } else if matches!(ch, '.' | '!' | '?' | '。' | '！' | '？') && saw_word {
            count += 1;
            saw_word = false;
        }
    }
    if saw_word {
        count += 1;
    }
    count
}

fn estimate_syllables(word: &str) -> u64 {
    let lower = word.to_ascii_lowercase();
    let mut count = 0_u64;
    let mut prev_vowel = false;
    for ch in lower.chars() {
        let is_vowel = matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
        if is_vowel && !prev_vowel {
            count += 1;
        }
        prev_vowel = is_vowel;
    }
    if lower.ends_with('e') && count > 1 {
        count -= 1;
    }
    count.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typst_prose_count_excludes_directives_and_math() {
        let doc = concat!(
            "#set page(paper: \"a4\")\n",
            "#import \"@preview/cetz:0.3.0\"\n",
            "= Native Typst Studio\n\n",
            "Ecclesia compiles documents natively with zero overhead.\n",
            "$ integral_0^infinity e^(-x^2) dif x = sqrt(pi)/2 $\n"
        );
        let rope = Rope::from_text(doc);
        let metrics = analyze_prose(
            &rope,
            "typst",
            Some(WordGoal {
                target_words: 20,
                prose_only: true,
            }),
        );
        assert_eq!(metrics.prose_words, 10);
        assert!(metrics.raw_words > metrics.prose_words);
        assert_eq!(metrics.goal_percent, Some(50.0));
        assert!(metrics.flesch_reading_ease.is_some());
    }

    #[test]
    fn markdown_prose_count_ignores_code_fences_and_links() {
        let doc = "# Heading\n\nRead [this guide](https://example.com) carefully.\n\n```rust\nfn ignored() {}\n```\n";
        let rope = Rope::from_text(doc);
        let metrics = analyze_prose(&rope, "markdown", None);
        assert_eq!(metrics.prose_words, 5);
    }

    #[test]
    fn prose_handles_markdown_parens_typst_dollars_latex_escapes_and_html_scripts() {
        // Markdown: keep parentheticals starting with 'h' or '/', skip only `](...)`
        let md = extract_prose(
            "Hello (helpful note) and [link](https://example.com/a_(b)).",
            "md",
        );
        assert!(md.contains("helpful"));
        assert!(md.contains("note"));
        assert!(md.contains("link"));
        assert!(!md.contains("example"));

        // Typst: `\$` stays prose and unclosed `$` on line 1 does not swallow line 2
        let typ = extract_prose("Price is \\$50.\nBroken $math\nNext line prose.", "typst");
        assert!(typ.contains("50"));
        assert!(typ.contains("Next line prose."));

        // LaTeX: `\%` does not start a comment
        let tex = extract_prose("50\\% of readers % real comment\nagree.", "latex");
        assert!(tex.contains("readers"));
        assert!(!tex.contains("real comment"));
        assert!(tex.contains("agree"));

        // HTML: `<` comparison kept, `<script>`/`<style>` stripped
        let html = extract_prose(
            "<style>.a{color:red}</style><script>var secret = 1;</script><p>If x < 5 and y > 3</p>",
            "html",
        );
        assert!(!html.contains("secret"));
        assert!(!html.contains("color"));
        assert!(html.contains("x < 5 and y > 3"));
    }
}
