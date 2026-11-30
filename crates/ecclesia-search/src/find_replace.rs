//! Find, replace, extended escape parsing, and ripgrep-powered project search.
//!
//! Project search walks directories with [`ignore::WalkBuilder`] (respecting
//! `.gitignore` and ignore rules) and scans files with [`grep_searcher`] and
//! [`grep_regex`].

use std::io;
use std::path::{Path, PathBuf};

use grep_matcher::Matcher as _;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::WalkBuilder;
use regex::{Captures, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Query interpretation mode for find/replace and project search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SearchMode {
    /// Exact literal text match (regex metacharacters are escaped).
    #[default]
    Literal,
    /// Literal text after interpreting `\n`, `\r`, `\t`, `\0`, `\\`, and `\xHH`.
    Extended,
    /// Regular expression syntax supported by the `regex` crate.
    Regex,
}

/// Case-matching behavior for searches and style tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CaseSensitivity {
    /// Distinguish uppercase from lowercase letters.
    #[default]
    Sensitive,
    /// Match letters regardless of case.
    Insensitive,
}

/// Word-boundary constraint for searches and style tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WordBoundary {
    /// Match anywhere, including inside larger identifiers.
    #[default]
    Any,
    /// Restrict matches to whole-word boundaries (`\b`).
    WholeWord,
}

/// Whether `.` in regular expressions matches `\n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DotMatchesNewline {
    /// `.` does not match `\n`.
    #[default]
    No,
    /// `.` matches `\n`.
    Yes,
}

/// Configuration for [`find_matches`], [`replace_all`], and [`search_project`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct SearchOptions {
    /// How the query string is interpreted.
    pub mode: SearchMode,
    /// Case sensitivity of the search.
    pub case_sensitivity: CaseSensitivity,
    /// Whether matches must sit on word boundaries.
    pub word_boundary: WordBoundary,
    /// Whether `.` matches newline characters in regex mode.
    pub dot_matches_newline: DotMatchesNewline,
}

/// Byte span and 0-based line/column position of a single match in a text buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MatchSpan {
    /// Inclusive starting byte offset within the searched text.
    pub start: usize,
    /// Exclusive ending byte offset within the searched text.
    pub end: usize,
    /// Zero-based line index where the match starts.
    pub line: usize,
    /// Zero-based character column within `line` where the match starts.
    pub column: usize,
}

/// Single matching line returned by [`search_project`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectLineMatch {
    /// One-based line number within the file.
    pub line_number: usize,
    /// Line contents with trailing `\r\n` or `\n` stripped.
    pub line_text: String,
    /// Inclusive-start / exclusive-end byte ranges of all matches within `line_text`.
    pub match_ranges: Vec<(usize, usize)>,
}

/// Aggregated search hits for a single file from [`search_project`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSearchMatches {
    /// Path to the matched file.
    pub path: PathBuf,
    /// Matching lines in ascending line-number order.
    pub matches: Vec<ProjectLineMatch>,
}

/// Errors produced by find, replace, extended escape decoding, or project search.
#[derive(Debug, Error)]
pub enum SearchError {
    /// The query string was empty.
    #[error("search query must not be empty")]
    EmptyQuery,
    /// Extended escape mode encountered a malformed escape sequence.
    #[error("invalid extended escape sequence: {0}")]
    InvalidEscape(String),
    /// Regular expression compilation failed.
    #[error("invalid regular expression: {0}")]
    InvalidRegex(String),
    /// Filesystem I/O error while opening or reading files.
    #[error("search I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Decodes Notepad++ extended escape sequences (`\n`, `\r`, `\t`, `\0`, `\\`, `\xHH`).
///
/// # Errors
///
/// Returns [`SearchError::InvalidEscape`] if `input` ends with a trailing
/// backslash or contains a `\x` escape without two valid hexadecimal digits.
pub fn unescape_extended(input: &str) -> Result<String, SearchError> {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else {
            return Err(SearchError::InvalidEscape(
                "trailing lone backslash".to_owned(),
            ));
        };
        match esc {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            'x' => {
                let h1 = chars.next().ok_or_else(|| {
                    SearchError::InvalidEscape("truncated \\xHH escape".to_owned())
                })?;
                let h2 = chars.next().ok_or_else(|| {
                    SearchError::InvalidEscape("truncated \\xHH escape".to_owned())
                })?;
                let d1 = h1.to_digit(16).ok_or_else(|| {
                    SearchError::InvalidEscape(format!("invalid hex digit '{h1}' in \\x escape"))
                })?;
                let d2 = h2.to_digit(16).ok_or_else(|| {
                    SearchError::InvalidEscape(format!("invalid hex digit '{h2}' in \\x escape"))
                })?;
                let byte = u8::try_from((d1 << 4) | d2).unwrap_or(0);
                out.push(char::from(byte));
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }

    Ok(out)
}

fn build_pattern_string(query: &str, opts: SearchOptions) -> Result<String, SearchError> {
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    let core = match opts.mode {
        SearchMode::Literal => regex::escape(query),
        SearchMode::Extended => regex::escape(&unescape_extended(query)?),
        SearchMode::Regex => query.to_owned(),
    };
    let bounded = match opts.word_boundary {
        WordBoundary::Any => core,
        WordBoundary::WholeWord => format!(r"\b(?:{core})\b"),
    };
    Ok(bounded)
}

fn compile_regex(query: &str, opts: SearchOptions) -> Result<Regex, SearchError> {
    let pattern = build_pattern_string(query, opts)?;
    RegexBuilder::new(&pattern)
        .case_insensitive(opts.case_sensitivity == CaseSensitivity::Insensitive)
        .dot_matches_new_line(opts.dot_matches_newline == DotMatchesNewline::Yes)
        .build()
        .map_err(|err| SearchError::InvalidRegex(err.to_string()))
}

/// Finds all non-overlapping matches of `query` in `text`.
///
/// # Errors
///
/// Returns [`SearchError`] if `query` is empty, has an invalid extended escape,
/// or fails regular expression compilation.
pub fn find_matches(
    text: &str,
    query: &str,
    opts: SearchOptions,
) -> Result<Vec<MatchSpan>, SearchError> {
    let re = compile_regex(query, opts)?;
    let mut matches = Vec::new();

    let mut cur_byte = 0usize;
    let mut cur_line = 0usize;
    let mut cur_col = 0usize;

    for m in re.find_iter(text) {
        let start = m.start();
        let gap = &text[cur_byte..start];
        if let Some(last_nl) = gap.rfind('\n') {
            cur_line += gap.as_bytes().iter().filter(|&&b| b == b'\n').count();
            cur_col = gap[last_nl + 1..].chars().count();
        } else {
            cur_col += gap.chars().count();
        }
        cur_byte = start;
        matches.push(MatchSpan {
            start,
            end: m.end(),
            line: cur_line,
            column: cur_col,
        });
    }

    Ok(matches)
}

/// Replaces all non-overlapping matches of `query` in `text`, returning the new text and replacement count.
///
/// In [`SearchMode::Literal`] mode, `replacement` is inserted verbatim (`$1` is
/// not expanded). In [`SearchMode::Extended`] mode, `replacement` is unescaped
/// with [`unescape_extended`] and inserted verbatim. In [`SearchMode::Regex`]
/// mode, standard `$1` / `${name}` capture group expansion applies.
///
/// # Errors
///
/// Returns [`SearchError`] if `query` is empty, if `query` or `replacement`
/// contains an invalid extended escape, or if regex compilation fails.
pub fn replace_all(
    text: &str,
    query: &str,
    replacement: &str,
    opts: SearchOptions,
) -> Result<(String, usize), SearchError> {
    let re = compile_regex(query, opts)?;

    match opts.mode {
        SearchMode::Literal => Ok(replace_all_literal(&re, text, replacement)),
        SearchMode::Extended => {
            let unescaped_rep = unescape_extended(replacement)?;
            Ok(replace_all_literal(&re, text, &unescaped_rep))
        }
        SearchMode::Regex => {
            let mut count = 0usize;
            let replaced = re
                .replace_all(text, |caps: &Captures<'_>| {
                    count += 1;
                    let mut dst = String::new();
                    caps.expand(replacement, &mut dst);
                    dst
                })
                .into_owned();
            Ok((replaced, count))
        }
    }
}

fn replace_all_literal(re: &Regex, text: &str, replacement: &str) -> (String, usize) {
    let mut out = String::new();
    let mut last_end = 0usize;
    let mut count = 0usize;
    for m in re.find_iter(text) {
        if count == 0 {
            out.reserve(text.len());
        }
        out.push_str(&text[last_end..m.start()]);
        out.push_str(replacement);
        last_end = m.end();
        count += 1;
    }
    if count == 0 {
        return (text.to_owned(), 0);
    }
    out.push_str(&text[last_end..]);
    (out, count)
}

struct ProjectSearchSink<'a> {
    matcher: &'a RegexMatcher,
    matches: &'a mut Vec<ProjectLineMatch>,
    remaining: &'a mut usize,
}

impl Sink for ProjectSearchSink<'_> {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        if *self.remaining == 0 {
            return Ok(false);
        }
        let raw = mat.bytes();
        let trimmed = raw
            .strip_suffix(b"\r\n")
            .or_else(|| raw.strip_suffix(b"\n"))
            .unwrap_or(raw);
        let line_number = usize::try_from(mat.line_number().unwrap_or(1)).unwrap_or(usize::MAX);
        let line_text = String::from_utf8_lossy(trimmed).into_owned();
        let mut match_ranges = Vec::new();
        let _ = self.matcher.find_iter(line_text.as_bytes(), |m| {
            match_ranges.push((m.start(), m.end()));
            true
        });
        self.matches.push(ProjectLineMatch {
            line_number,
            line_text,
            match_ranges,
        });
        *self.remaining -= 1;
        Ok(*self.remaining > 0)
    }
}

/// Searches files under `root` using the ripgrep engine (`ignore` + `grep-searcher` + `grep-regex`).
///
/// Respects `.gitignore` and standard ignore files, skips binary files containing
/// NUL bytes, and stops once `max_results` matching lines have been collected.
/// Results are sorted deterministically by file path.
///
/// # Errors
///
/// Returns [`SearchError`] if `query` is empty or invalid, or if `root` does not exist.
pub fn search_project(
    root: &Path,
    query: &str,
    opts: SearchOptions,
    max_results: usize,
) -> Result<Vec<FileSearchMatches>, SearchError> {
    let base_pattern = build_pattern_string(query, opts)?;
    if !root.exists() {
        return Err(SearchError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!("search root does not exist: {}", root.display()),
        )));
    }
    if max_results == 0 {
        return Ok(Vec::new());
    }

    let pattern = if opts.dot_matches_newline == DotMatchesNewline::Yes {
        format!("(?s){base_pattern}")
    } else {
        base_pattern
    };

    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(opts.case_sensitivity == CaseSensitivity::Insensitive)
        .multi_line(true)
        .build(&pattern)
        .map_err(|err| SearchError::InvalidRegex(err.to_string()))?;

    let mut searcher = SearcherBuilder::new()
        .line_number(true)
        .multi_line(opts.dot_matches_newline == DotMatchesNewline::Yes || pattern.contains('\n'))
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .build();

    let mut remaining = max_results;
    let mut results = Vec::new();

    for entry in WalkBuilder::new(root).build() {
        if remaining == 0 {
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        let mut file_matches = Vec::new();
        let sink = ProjectSearchSink {
            matcher: &matcher,
            matches: &mut file_matches,
            remaining: &mut remaining,
        };
        if searcher.search_path(&matcher, path, sink).is_err() {
            continue;
        }
        if !file_matches.is_empty() {
            results.push(FileSearchMatches {
                path: path.to_path_buf(),
                matches: file_matches,
            });
        }
    }

    results.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(results)
}
