//! Workspace-wide search and replace with diff previews and atomic writes.
//!
//! Inspired by `grug-far.nvim`, this module supports literal and regex queries,
//! zero-dependency include/exclude glob filtering with `!pattern` negation,
//! per-line `before -> after` diff previews, and atomic `.tmp` + `rename` writes
//! for selected files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use regex::{Captures, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::fuzzy_picker::walk_workspace_text_files;

/// Maximum file size eligible for workspace replace previews (5 MiB).
const MAX_REPLACE_FILE_BYTES: u64 = 5 * 1024 * 1024;

/// Counter used to guarantee unique sibling temporary file names during atomic writes.
static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Parameters controlling workspace search and replace preview/execution.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkspaceReplaceQuery {
    /// Search pattern (literal text or regular expression).
    pub pattern: String,
    /// Replacement string (`$1` / `${name}` capture expansion applies when `use_regex` is `true`).
    pub replacement: String,
    /// Whether pattern matching distinguishes letter case.
    pub case_sensitive: bool,
    /// Whether `pattern` is interpreted as a regular expression.
    pub use_regex: bool,
    /// Comma- or whitespace-separated include globs (supports `!pattern` negation).
    pub include_glob: String,
    /// Comma- or whitespace-separated exclude globs.
    pub exclude_glob: String,
}

/// Preview of a single modified line before and after replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceLinePreview {
    /// One-based line number within the file.
    pub line_number: usize,
    /// Original line text without trailing line ending.
    pub before: String,
    /// Replacement result for this line without trailing line ending.
    pub after: String,
    /// Number of matches replaced on this line.
    pub match_count: usize,
}

/// Aggregated replacement preview for one workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReplacePreview {
    /// Workspace-relative file path normalized with `/` separators.
    pub rel_path: String,
    /// Absolute path to the file on disk.
    pub abs_path: PathBuf,
    /// Total number of replacements across all matching lines in this file.
    pub total_matches: usize,
    /// Per-line `before -> after` previews in ascending line-number order.
    pub lines: Vec<ReplaceLinePreview>,
    /// Whether this file is selected to be written by [`apply_workspace_replace`].
    pub selected: bool,
}

/// Summary of an [`apply_workspace_replace`] run.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkspaceReplaceSummary {
    /// Number of files modified and atomically replaced on disk.
    pub files_updated: usize,
    /// Total number of replacements written across all updated files.
    pub total_replacements: usize,
    /// Per-file or query error messages encountered during application.
    pub errors: Vec<String>,
}

/// Evaluates whether `rel_path` matches a comma- or whitespace-separated glob list.
///
/// Supports `*` (any characters except `/`), `**` / `**/` (across directory
/// boundaries), `?` (single non-`/` character), bracket character classes such as
/// `[a-z]` or `[!0-9]`, and `!pattern` negation entries.
///
/// Patterns without a `/` separator match against the file's basename so `*.rs`
/// matches both `lib.rs` and `src/nested/lib.rs`. Patterns containing `/` match
/// against the full normalized relative path.
///
/// An empty or whitespace-only `glob_list` matches every path. If only `!pattern`
/// negations are provided, every path matches unless excluded by a negation.
#[must_use]
pub fn matches_glob_pattern(rel_path: &str, glob_list: &str) -> bool {
    let norm_path = normalize_path_slashes(rel_path);
    let basename = norm_path.rsplit('/').next().unwrap_or(&norm_path);

    let mut positives: Vec<&str> = Vec::new();
    let mut negatives: Vec<&str> = Vec::new();

    for raw_token in glob_list.split(|c: char| c == ',' || c.is_whitespace()) {
        let token = raw_token.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(neg) = token.strip_prefix('!') {
            if !neg.is_empty() {
                negatives.push(neg);
            }
        } else {
            positives.push(token);
        }
    }

    if positives.is_empty() && negatives.is_empty() {
        return true;
    }

    let matched_positive = if positives.is_empty() {
        true
    } else {
        positives
            .iter()
            .any(|pat| match_single_glob(&norm_path, basename, pat))
    };

    if !matched_positive {
        return false;
    }

    !negatives
        .iter()
        .any(|pat| match_single_glob(&norm_path, basename, pat))
}

fn normalize_path_slashes(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    replaced.strip_prefix("./").unwrap_or(&replaced).to_owned()
}

fn match_single_glob(norm_path: &str, basename: &str, raw_pattern: &str) -> bool {
    let pattern = normalize_path_slashes(raw_pattern);
    if pattern.contains('/') {
        glob_match_chars(&pattern, norm_path)
    } else {
        glob_match_chars(&pattern, basename) || glob_match_chars(&pattern, norm_path)
    }
}

/// Token in a compiled glob pattern.
#[derive(Debug, Clone)]
enum GlobToken {
    Literal(char),
    AnyNonSlash,
    StarNonSlash,
    DoubleStar,
    DoubleStarDir,
    CharClass {
        negated: bool,
        items: Vec<CharClassItem>,
    },
}

#[derive(Debug, Clone, Copy)]
enum CharClassItem {
    Single(char),
    Range(char, char),
}

fn parse_glob_tokens(pattern: &str) -> Vec<GlobToken> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0usize;

    while i < chars.len() {
        match chars[i] {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    // Collapse runs of `*`.
                    while i < chars.len() && chars[i] == '*' {
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == '/' {
                        i += 1;
                        tokens.push(GlobToken::DoubleStarDir);
                    } else {
                        tokens.push(GlobToken::DoubleStar);
                    }
                } else {
                    i += 1;
                    tokens.push(GlobToken::StarNonSlash);
                }
            }
            '?' => {
                i += 1;
                tokens.push(GlobToken::AnyNonSlash);
            }
            '[' => {
                if let Some((token, next_i)) = parse_char_class(&chars, i) {
                    tokens.push(token);
                    i = next_i;
                } else {
                    tokens.push(GlobToken::Literal('['));
                    i += 1;
                }
            }
            ch => {
                tokens.push(GlobToken::Literal(ch));
                i += 1;
            }
        }
    }

    tokens
}

fn parse_char_class(chars: &[char], open_idx: usize) -> Option<(GlobToken, usize)> {
    let mut i = open_idx + 1;
    if i >= chars.len() {
        return None;
    }
    let negated = if chars[i] == '!' || chars[i] == '^' {
        i += 1;
        true
    } else {
        false
    };
    let mut items = Vec::new();
    while i < chars.len() {
        if chars[i] == ']' && !items.is_empty() {
            return Some((GlobToken::CharClass { negated, items }, i + 1));
        }
        let start_ch = chars[i];
        if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
            let end_ch = chars[i + 2];
            items.push(CharClassItem::Range(start_ch, end_ch));
            i += 3;
        } else {
            items.push(CharClassItem::Single(start_ch));
            i += 1;
        }
    }
    None
}

fn matches_char_class(ch: char, negated: bool, items: &[CharClassItem]) -> bool {
    if ch == '/' {
        return false;
    }
    let in_set = items.iter().any(|item| match *item {
        CharClassItem::Single(c) => ch == c,
        CharClassItem::Range(lo, hi) => lo <= ch && ch <= hi,
    });
    if negated { !in_set } else { in_set }
}

/// Linear-memory dynamic-programming glob matcher (`O(tokens * text_chars)`).
fn glob_match_chars(pattern: &str, text: &str) -> bool {
    let tokens = parse_glob_tokens(pattern);
    let text_chars: Vec<char> = text.chars().collect();
    let n = text_chars.len();

    let mut dp = vec![false; n + 1];
    let mut next = vec![false; n + 1];
    dp[0] = true;

    for token in &tokens {
        next.fill(false);
        match token {
            GlobToken::Literal(expected) => {
                for j in 0..n {
                    if dp[j] && text_chars[j] == *expected {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::AnyNonSlash => {
                for j in 0..n {
                    if dp[j] && text_chars[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::CharClass { negated, items } => {
                for j in 0..n {
                    if dp[j] && matches_char_class(text_chars[j], *negated, items) {
                        next[j + 1] = true;
                    }
                }
            }
            GlobToken::StarNonSlash => {
                let mut active = false;
                for j in 0..=n {
                    if dp[j] {
                        active = true;
                    }
                    if active {
                        next[j] = true;
                    }
                    if j < n && text_chars[j] == '/' {
                        active = false;
                    }
                }
            }
            GlobToken::DoubleStar => {
                let mut active = false;
                for j in 0..=n {
                    if dp[j] {
                        active = true;
                    }
                    if active {
                        next[j] = true;
                    }
                }
            }
            GlobToken::DoubleStarDir => {
                // `**/` matches zero directories OR any prefix ending right after `/`.
                let mut active = false;
                for j in 0..=n {
                    if dp[j] {
                        active = true;
                        next[j] = true;
                    }
                    if active && j < n && text_chars[j] == '/' {
                        next[j + 1] = true;
                    }
                }
            }
        }
        std::mem::swap(&mut dp, &mut next);
    }

    dp[n]
}

fn compile_query_regex(query: &WorkspaceReplaceQuery) -> Result<Regex, String> {
    if query.pattern.is_empty() {
        return Err("search pattern must not be empty".to_owned());
    }
    let pattern = if query.use_regex {
        query.pattern.clone()
    } else {
        regex::escape(&query.pattern)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!query.case_sensitive)
        .build()
        .map_err(|err| format!("invalid regular expression: {err}"))
}

fn replace_in_line(re: &Regex, line: &str, query: &WorkspaceReplaceQuery) -> (String, usize) {
    if !query.use_regex {
        let mut out = String::new();
        let mut last_end = 0usize;
        let mut count = 0usize;
        for m in re.find_iter(line) {
            if count == 0 {
                out.reserve(line.len());
            }
            out.push_str(&line[last_end..m.start()]);
            out.push_str(&query.replacement);
            last_end = m.end();
            count += 1;
        }
        if count == 0 {
            return (line.to_owned(), 0);
        }
        out.push_str(&line[last_end..]);
        return (out, count);
    }

    let mut count = 0usize;
    let replaced = re
        .replace_all(line, |caps: &Captures<'_>| {
            count += 1;
            let mut dst = String::new();
            caps.expand(&query.replacement, &mut dst);
            dst
        })
        .into_owned();
    (replaced, count)
}

/// Computes exact per-file `before -> after` replacement previews across `root`.
///
/// Skips `.git`, `target`, `node_modules`, `.ecclesia`, `dist`, binary files,
/// files larger than 5 MiB, and files filtered out by `query.include_glob` or
/// `query.exclude_glob`. Stops collecting files once `max_files` matching files
/// have been found.
///
/// # Errors
///
/// Returns `Err` if `query.pattern` is empty, `root` does not exist, or `query.pattern`
/// is an invalid regular expression when `query.use_regex` is `true`.
pub fn preview_workspace_replace(
    root: &Path,
    query: &WorkspaceReplaceQuery,
    max_files: usize,
) -> Result<Vec<FileReplacePreview>, String> {
    let re = compile_query_regex(query)?;
    if !root.exists() {
        return Err(format!("workspace root does not exist: {}", root.display()));
    }
    if max_files == 0 {
        return Ok(Vec::new());
    }

    let has_include = !query.include_glob.trim().is_empty();
    let has_exclude = !query.exclude_glob.trim().is_empty();
    let mut previews = Vec::new();

    walk_workspace_text_files(root, Some(MAX_REPLACE_FILE_BYTES), |entry| {
        if has_include && !matches_glob_pattern(&entry.rel_path, &query.include_glob) {
            return true;
        }
        if has_exclude && matches_glob_pattern(&entry.rel_path, &query.exclude_glob) {
            return true;
        }

        let Ok(content) = fs::read_to_string(&entry.abs_path) else {
            return true;
        };

        let mut lines = Vec::new();
        let mut total_matches = 0usize;

        for (idx, raw_line) in content.lines().enumerate() {
            let before = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            let (after, match_count) = replace_in_line(&re, before, query);
            if match_count > 0 {
                total_matches += match_count;
                lines.push(ReplaceLinePreview {
                    line_number: idx + 1,
                    before: before.to_owned(),
                    after,
                    match_count,
                });
            }
        }

        if total_matches > 0 {
            previews.push(FileReplacePreview {
                rel_path: entry.rel_path,
                abs_path: entry.abs_path,
                total_matches,
                lines,
                selected: true,
            });
        }

        previews.len() < max_files
    });

    previews.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(previews)
}

/// Splits `content` into `(line_without_eol, eol_slice)` pairs preserving exact CRLF/LF endings.
fn split_lines_preserving_eol(content: &str) -> Vec<(&str, &str)> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let bytes = content.as_bytes();

    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if idx > start && bytes[idx - 1] == b'\r' {
                parts.push((&content[start..idx - 1], &content[idx - 1..=idx]));
            } else {
                parts.push((&content[start..idx], &content[idx..=idx]));
            }
            start = idx + 1;
        }
    }

    if start < content.len() {
        parts.push((&content[start..], ""));
    }

    parts
}

/// Writes `contents` to `target` atomically via a sibling `.tmp` file and `rename`.
fn write_file_atomic(target: &Path, contents: &str) -> Result<(), String> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{file_name}.ecclesia_replace_{}_{seq}.tmp",
        std::process::id()
    ));

    if let Err(err) = fs::write(&tmp_path, contents.as_bytes()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed writing temp file {}: {err}",
            tmp_path.display()
        ));
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed replacing {} with {}: {err}",
            target.display(),
            tmp_path.display()
        ));
    }

    Ok(())
}

/// Applies `query` replacements atomically to all files in `previews` where `selected` is `true`.
///
/// Preserves UTF-8 encoding and original line endings (`\r\n` vs `\n`), writing
/// each updated file via a sibling `.tmp` file followed by `rename`. Unselected
/// files are never touched.
#[must_use]
pub fn apply_workspace_replace(
    previews: &[FileReplacePreview],
    query: &WorkspaceReplaceQuery,
) -> WorkspaceReplaceSummary {
    let mut summary = WorkspaceReplaceSummary::default();
    let re = match compile_query_regex(query) {
        Ok(re) => re,
        Err(err) => {
            summary.errors.push(err);
            return summary;
        }
    };

    for preview in previews {
        if !preview.selected {
            continue;
        }

        let content = match fs::read_to_string(&preview.abs_path) {
            Ok(c) => c,
            Err(err) => {
                summary
                    .errors
                    .push(format!("failed reading {}: {err}", preview.rel_path));
                continue;
            }
        };

        let mut updated = String::with_capacity(content.len());
        let mut file_replacements = 0usize;

        for (line, eol) in split_lines_preserving_eol(&content) {
            let (replaced, count) = replace_in_line(&re, line, query);
            file_replacements += count;
            updated.push_str(&replaced);
            updated.push_str(eol);
        }

        if file_replacements == 0 {
            continue;
        }

        match write_file_atomic(&preview.abs_path, &updated) {
            Ok(()) => {
                summary.files_updated += 1;
                summary.total_replacements += file_replacements;
            }
            Err(err) => {
                summary.errors.push(format!("{}: {err}", preview.rel_path));
            }
        }
    }

    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_ws_replace_{label}_{}_{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn glob_matcher_supports_lists_paths_wildcards_and_negations() {
        assert!(matches_glob_pattern("src/lib.rs", ""));
        assert!(matches_glob_pattern("src/lib.rs", "*.rs, *.md"));
        assert!(matches_glob_pattern("docs/notes.typ", "*.typ *.md"));
        assert!(!matches_glob_pattern("src/lib.rs", "*.typ, *.md"));

        assert!(matches_glob_pattern("src/main.rs", "src/*.rs"));
        assert!(!matches_glob_pattern("src/nested/main.rs", "src/*.rs"));
        assert!(matches_glob_pattern("src/main.rs", "src/**/*.rs"));
        assert!(matches_glob_pattern("src/a/b/main.rs", "src/**/*.rs"));
        assert!(matches_glob_pattern("src\\a\\main.rs", "src/**/*.rs"));

        assert!(matches_glob_pattern("src/app.rs", "*.rs, !*test*"));
        assert!(!matches_glob_pattern("src/app_test.rs", "*.rs, !*test*"));
        assert!(matches_glob_pattern("src/app.rs", "!*.lock"));
        assert!(!matches_glob_pattern("Cargo.lock", "!*.lock"));
        assert!(matches_glob_pattern("file1.txt", "file?.txt"));
        assert!(matches_glob_pattern("file2.txt", "file[0-9].txt"));
        assert!(!matches_glob_pattern("filea.txt", "file[0-9].txt"));
    }

    #[test]
    fn preview_and_atomic_apply_respects_selection_globs_regex_and_eol() {
        let root = make_temp_dir("apply");
        fs::create_dir_all(root.join("src")).expect("src dir");
        fs::create_dir_all(root.join("docs")).expect("docs dir");
        fs::create_dir_all(root.join("target")).expect("target dir");

        fs::write(
            root.join("src/a.rs"),
            "let foo_1 = 10;\r\nlet foo_2 = 20;\r\n",
        )
        .expect("write a.rs");
        fs::write(root.join("src/b.rs"), "let foo_3 = 30;\n").expect("write b.rs");
        fs::write(root.join("docs/guide.md"), "foo_9 in markdown\n").expect("write md");
        fs::write(root.join("target/gen.rs"), "let foo_0 = 0;\n").expect("write target");

        let query = WorkspaceReplaceQuery {
            pattern: r"foo_(\d+)".to_owned(),
            replacement: "bar_$1".to_owned(),
            case_sensitive: true,
            use_regex: true,
            include_glob: "*.rs, !*ignored*".to_owned(),
            exclude_glob: "docs/*".to_owned(),
        };

        let mut previews = preview_workspace_replace(&root, &query, 50).expect("preview ok");
        assert_eq!(previews.len(), 2);
        assert_eq!(previews[0].rel_path, "src/a.rs");
        assert_eq!(previews[0].total_matches, 2);
        assert_eq!(previews[0].lines[0].before, "let foo_1 = 10;");
        assert_eq!(previews[0].lines[0].after, "let bar_1 = 10;");
        assert_eq!(previews[1].rel_path, "src/b.rs");

        // Deselect src/b.rs so only src/a.rs is updated.
        previews[1].selected = false;

        let summary = apply_workspace_replace(&previews, &query);
        assert_eq!(summary.files_updated, 1);
        assert_eq!(summary.total_replacements, 2);
        assert!(summary.errors.is_empty());

        // CRLF preserved in src/a.rs; src/b.rs and docs/guide.md untouched.
        assert_eq!(
            fs::read_to_string(root.join("src/a.rs")).expect("read a.rs"),
            "let bar_1 = 10;\r\nlet bar_2 = 20;\r\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("src/b.rs")).expect("read b.rs"),
            "let foo_3 = 30;\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("docs/guide.md")).expect("read md"),
            "foo_9 in markdown\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn literal_mode_does_not_expand_capture_groups_and_reports_invalid_regex() {
        let root = make_temp_dir("literal");
        fs::write(root.join("note.txt"), "price is OLD\n").expect("write note");

        let lit_query = WorkspaceReplaceQuery {
            pattern: "old".to_owned(),
            replacement: "$100".to_owned(),
            case_sensitive: false,
            use_regex: false,
            include_glob: String::new(),
            exclude_glob: String::new(),
        };

        let previews = preview_workspace_replace(&root, &lit_query, 10).expect("preview");
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].lines[0].after, "price is $100");

        let summary = apply_workspace_replace(&previews, &lit_query);
        assert_eq!(summary.files_updated, 1);
        assert_eq!(
            fs::read_to_string(root.join("note.txt")).expect("read note"),
            "price is $100\n"
        );

        let bad_regex = WorkspaceReplaceQuery {
            pattern: "[unclosed".to_owned(),
            use_regex: true,
            ..WorkspaceReplaceQuery::default()
        };
        assert!(preview_workspace_replace(&root, &bad_regex, 10).is_err());

        let _ = fs::remove_dir_all(&root);
    }
}
