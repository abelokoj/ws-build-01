//! Rich normal text editing & writing utilities: smart AP/Chicago Title Case, smart curly vs
//! straight quotes, slugify, line numbering/bulleting/quoting, whitespace normalization, ROT13,
//! character reversal, URL/email extraction, and comprehensive document/selection statistics.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// Comprehensive writing & selection metrics displayed in the status bar and Word Count popover.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TextStats {
    /// Total word count.
    pub words: usize,
    /// Total Unicode scalar characters (including spaces and newlines).
    pub chars: usize,
    /// Non-whitespace character count.
    pub chars_no_spaces: usize,
    /// Total line count (`0` for empty input).
    pub lines: usize,
    /// Estimated sentence count.
    pub sentences: usize,
    /// Non-empty paragraph count.
    pub paragraphs: usize,
    /// Count of distinct case-insensitive words.
    pub unique_words: usize,
    /// Estimated silent reading time in seconds (~238 WPM).
    pub reading_seconds: usize,
    /// Estimated aloud speaking time in seconds (~150 WPM).
    pub speaking_seconds: usize,
    /// Top most frequent meaningful words `(word, count)`.
    pub top_words: Vec<(String, usize)>,
}

/// Computes comprehensive writing statistics for any buffer or active text selection.
#[must_use]
pub fn compute_text_stats(text: &str) -> TextStats {
    if text.is_empty() {
        return TextStats::default();
    }

    let chars = text.chars().count();
    let chars_no_spaces = text.chars().filter(|c| !c.is_whitespace()).count();
    let lines = text.lines().count().max(1);

    let mut words = 0_usize;
    let mut sentences = 0_usize;
    let mut freq: HashMap<String, usize> = HashMap::new();
    let mut unique: HashSet<String> = HashSet::new();

    let mut in_word = false;
    let mut current_word = String::new();
    let mut seen_word_in_sentence = false;

    for ch in text.chars() {
        if ch.is_alphanumeric() || (ch == '\'' && in_word) {
            if !in_word {
                in_word = true;
                words += 1;
                seen_word_in_sentence = true;
            }
            for lc in ch.to_lowercase() {
                current_word.push(lc);
            }
        } else {
            if in_word {
                let cleaned = current_word.trim_matches('\'').to_owned();
                current_word.clear();
                in_word = false;
                if !cleaned.is_empty() {
                    unique.insert(cleaned.clone());
                    if cleaned.len() >= 3 && !is_stopword(&cleaned) {
                        *freq.entry(cleaned).or_insert(0) += 1;
                    }
                }
            }
            if matches!(ch, '.' | '!' | '?') && seen_word_in_sentence {
                sentences += 1;
                seen_word_in_sentence = false;
            }
        }
    }
    if in_word {
        let cleaned = current_word.trim_matches('\'').to_owned();
        if !cleaned.is_empty() {
            unique.insert(cleaned.clone());
            if cleaned.len() >= 3 && !is_stopword(&cleaned) {
                *freq.entry(cleaned).or_insert(0) += 1;
            }
        }
    }
    if seen_word_in_sentence && words > 0 {
        sentences = sentences.max(1);
    }

    let mut paragraphs = 0_usize;
    let mut in_para = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            in_para = false;
        } else if !in_para {
            paragraphs += 1;
            in_para = true;
        }
    }

    let reading_seconds = if words == 0 {
        0
    } else {
        (words * 60).div_ceil(238)
    };
    let speaking_seconds = if words == 0 {
        0
    } else {
        (words * 60).div_ceil(150)
    };

    let mut top_words: Vec<(String, usize)> = freq.into_iter().collect();
    top_words.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top_words.truncate(6);

    TextStats {
        words,
        chars,
        chars_no_spaces,
        lines,
        sentences,
        paragraphs,
        unique_words: unique.len(),
        reading_seconds,
        speaking_seconds,
        top_words,
    }
}

fn is_stopword(w: &str) -> bool {
    matches!(
        w,
        "the"
            | "and"
            | "for"
            | "that"
            | "with"
            | "this"
            | "from"
            | "are"
            | "was"
            | "were"
            | "have"
            | "has"
            | "had"
            | "not"
            | "but"
            | "you"
            | "your"
            | "our"
            | "their"
            | "they"
            | "them"
            | "his"
            | "her"
            | "its"
            | "can"
            | "will"
            | "would"
            | "could"
            | "should"
            | "into"
            | "about"
            | "than"
            | "then"
            | "also"
            | "just"
            | "more"
            | "when"
            | "where"
            | "which"
            | "while"
            | "what"
            | "who"
            | "how"
            | "why"
            | "all"
            | "any"
            | "some"
            | "one"
            | "two"
    )
}

/// Converts text into smart AP/Chicago **Title Case** (preserving lowercase minor words like
/// `a`, `an`, `the`, `of`, `in`, `to`, `and` in the middle of a title while always capitalizing
/// the first word, last word, and words after `:`, em-dash, or `-`).
#[must_use]
pub fn smart_title_case(input: &str) -> String {
    if !input.contains('\n') {
        return smart_title_case_line(input);
    }
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let lines: Vec<String> = input.lines().map(smart_title_case_line).collect();
    let mut out = lines.join(eol);
    if trailing {
        out.push_str(eol);
    }
    out
}

fn smart_title_case_line(line: &str) -> String {
    const MINOR_WORDS: &[&str] = &[
        "a", "an", "and", "as", "at", "but", "by", "en", "for", "if", "in", "nor", "of", "off",
        "on", "or", "per", "so", "the", "to", "up", "v", "via", "vs", "yet",
    ];

    // Collect word token byte spans.
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in line.char_indices() {
        let is_word_ch = ch.is_alphanumeric() || (ch == '\'' && start.is_some());
        if is_word_ch {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            tokens.push((s, idx));
        }
    }
    if let Some(s) = start {
        tokens.push((s, line.len()));
    }

    if tokens.is_empty() {
        return line.to_owned();
    }

    let mut out = String::with_capacity(line.len());
    let mut cursor = 0_usize;
    let last_idx = tokens.len() - 1;

    for (i, &(s, e)) in tokens.iter().enumerate() {
        let gap = &line[cursor..s];
        out.push_str(gap);
        let word = &line[s..e];
        let lower = word.to_lowercase();
        let after_major_punct = gap
            .trim_end()
            .ends_with([':', '\u{2014}', '\u{2013}', '-', '.', '!', '?']);
        let keep_lower =
            i > 0 && i < last_idx && !after_major_punct && MINOR_WORDS.contains(&lower.as_str());

        if keep_lower {
            out.push_str(&lower);
        } else {
            let mut chars = lower.chars();
            if let Some(first) = chars.next() {
                for uc in first.to_uppercase() {
                    out.push(uc);
                }
                out.push_str(chars.as_str());
            }
        }
        cursor = e;
    }
    out.push_str(&line[cursor..]);
    out
}

/// Converts straight ASCII quotes (`"..."`, `'...'`) into typographic curly quotes (`“...”`, `‘...’`).
#[must_use]
pub fn smart_quotes(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 16);
    for (i, &ch) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|p| chars.get(p).copied());
        let next = chars.get(i + 1).copied();
        let is_opening = prev.is_none_or(|p| {
            p.is_whitespace() || matches!(p, '(' | '[' | '{' | '\u{2014}' | '\u{2013}' | '-')
        });
        match ch {
            '"' => {
                if is_opening {
                    out.push('“');
                } else {
                    out.push('”');
                }
            }
            '\'' => {
                // Apostrophe inside contractions (`don't`, `it's`) -> right single curly quote `’`.
                if prev.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric)
                {
                    out.push('’');
                } else if is_opening {
                    out.push('‘');
                } else {
                    out.push('’');
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Converts typographic curly quotes (`“”`, `‘’`) and en/em dashes back into plain ASCII quotes.
#[must_use]
pub fn straighten_quotes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '“' | '”' | '„' | '‟' => out.push('"'),
            '‘' | '’' | '‚' | '‛' => out.push('\''),
            _ => out.push(ch),
        }
    }
    out
}

/// Converts text into a URL-friendly lowercase hyphenated slug (`Hello, World! 2026` -> `hello-world-2026`).
#[must_use]
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_hyphen = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_hyphen = false;
        } else if !prev_hyphen
            && (ch.is_whitespace() || matches!(ch, '-' | '_' | '/' | '.' | ':' | ','))
        {
            out.push('-');
            prev_hyphen = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Prepends 1-based line numbers (`1. `, `2. `, ...) to every line.
#[must_use]
pub fn number_lines(input: &str) -> String {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let lines: Vec<String> = input
        .lines()
        .enumerate()
        .map(|(i, line)| format!("{}. {line}", i + 1))
        .collect();
    let mut out = lines.join(eol);
    if trailing && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Prefixes every non-empty line with `- ` (or strips `- ` if all non-empty lines are already bulleted).
#[must_use]
pub fn toggle_bullet_lines(input: &str) -> String {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let raw_lines: Vec<&str> = input.lines().collect();
    let all_bulleted = raw_lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_start().starts_with("- "));

    let lines: Vec<String> = raw_lines
        .into_iter()
        .map(|line| {
            if line.trim().is_empty() {
                line.to_owned()
            } else if all_bulleted {
                line.replacen("- ", "", 1)
            } else {
                format!("- {line}")
            }
        })
        .collect();
    let mut out = lines.join(eol);
    if trailing && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Prefixes every line with `> ` (or removes `> ` if all lines are already quoted).
#[must_use]
pub fn toggle_quote_lines(input: &str) -> String {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let raw_lines: Vec<&str> = input.lines().collect();
    let all_quoted = raw_lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_start().starts_with("> "));

    let lines: Vec<String> = raw_lines
        .into_iter()
        .map(|line| {
            if all_quoted {
                line.replacen("> ", "", 1)
            } else {
                format!("> {line}")
            }
        })
        .collect();
    let mut out = lines.join(eol);
    if trailing && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Collapses runs of multiple inline spaces/tabs into a single space while preserving line breaks
/// and reducing multiple consecutive blank lines to a single blank line.
#[must_use]
pub fn collapse_whitespace(input: &str) -> String {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let mut out_lines: Vec<String> = Vec::new();
    let mut prev_blank = false;

    for raw in input.lines() {
        let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            if !prev_blank {
                out_lines.push(String::new());
                prev_blank = true;
            }
        } else {
            out_lines.push(collapsed);
            prev_blank = false;
        }
    }

    let mut out = out_lines.join(eol);
    if trailing && !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Reverses Unicode scalar characters in `input`.
#[must_use]
pub fn reverse_characters(input: &str) -> String {
    input.chars().rev().collect()
}

/// Applies reversible ROT13 cipher to ASCII letters.
#[must_use]
pub fn rot13(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            'a'..='m' | 'A'..='M' => ((c as u8) + 13) as char,
            'n'..='z' | 'N'..='Z' => ((c as u8) - 13) as char,
            _ => c,
        })
        .collect()
}

/// Extracts all unique `http://` and `https://` URLs found in `input`, preserving first-seen order.
#[must_use]
pub fn extract_urls(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    for token in input.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | ';' | '.' | '!' | '?'
            )
        });
        if (cleaned.starts_with("https://") || cleaned.starts_with("http://"))
            && cleaned.len() > 10
            && seen.insert(cleaned.to_owned())
        {
            urls.push(cleaned.to_owned());
        }
    }
    urls
}

/// Extracts all unique email addresses found in `input`, preserving first-seen order.
#[must_use]
pub fn extract_emails(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut emails = Vec::new();
    for token in input.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | ';' | '.' | ':' | '!' | '?'
            )
        });
        if let Some((local, domain)) = cleaned.split_once('@')
            && !local.is_empty()
            && !domain.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
            && !cleaned.contains("..")
            && seen.insert(cleaned.to_owned())
        {
            emails.push(cleaned.to_owned());
        }
    }
    emails
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_title_case_respects_minor_words_and_boundaries() {
        assert_eq!(
            smart_title_case("the quick brown fox jumps over a lazy dog in the park"),
            "The Quick Brown Fox Jumps Over a Lazy Dog in the Park"
        );
        assert_eq!(
            smart_title_case("ecclesia editor: a guide to native typst"),
            "Ecclesia Editor: A Guide to Native Typst"
        );
    }

    #[test]
    fn quotes_slugify_and_line_helpers_work() {
        assert_eq!(
            smart_quotes("\"Hello,\" she said. It's fine."),
            "“Hello,” she said. It’s fine."
        );
        assert_eq!(straighten_quotes("“Hello,” ‘world’"), "\"Hello,\" 'world'");
        assert_eq!(
            slugify("Ecclesia Editor: Fast & Native! 2026"),
            "ecclesia-editor-fast-native-2026"
        );
        assert_eq!(number_lines("alpha\nbeta\n"), "1. alpha\n2. beta\n");
        assert_eq!(toggle_bullet_lines("a\nb"), "- a\n- b");
        assert_eq!(toggle_bullet_lines("- a\n- b"), "a\nb");
        assert_eq!(toggle_quote_lines("a\nb"), "> a\n> b");
        assert_eq!(collapse_whitespace("a   b\n\n\nc   d"), "a b\n\nc d");
        assert_eq!(rot13(&rot13("Hello Rust!")), "Hello Rust!");
        assert_eq!(reverse_characters("abc"), "cba");
        assert_eq!(
            extract_urls("Visit https://ecclesia.dev/docs and http://example.org."),
            vec!["https://ecclesia.dev/docs", "http://example.org"]
        );
        assert_eq!(
            extract_emails("Contact author@ecclesia.dev or team@example.org!"),
            vec!["author@ecclesia.dev", "team@example.org"]
        );
    }

    #[test]
    fn text_stats_counts_words_sentences_paragraphs_and_frequencies() {
        let stats = compute_text_stats(
            "Rust is blazingly fast. Rust builds native apps!\n\nNative apps feel great.",
        );
        assert_eq!(stats.words, 12);
        assert_eq!(stats.sentences, 3);
        assert_eq!(stats.paragraphs, 2);
        assert_eq!(stats.lines, 3);
        assert!(stats.reading_seconds >= 1);
        assert!(stats.speaking_seconds >= stats.reading_seconds);
        assert!(stats.top_words.iter().any(|(w, c)| w == "rust" && *c == 2));
    }
}
