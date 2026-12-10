//! Structured `TODO`/`FIXME`/`HACK`/`WARN`/`PERF`/`NOTE` comment scanner.
//!
//! Inspired by `todo-comments.nvim`, this module recognizes structured comment
//! annotations across `//`, `#`, `--`, `/* ... */`, `%`, and `;` comment styles
//! for both in-memory buffers and workspace trees.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fuzzy_picker::walk_workspace_text_files;

/// Maximum file size scanned by [`scan_workspace_todos`] (2 MiB).
const MAX_TODO_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Normalized category for a structured comment annotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TodoKind {
    /// Action item or follow-up work (`TODO:`).
    Todo,
    /// Known defect or broken behavior (`FIXME:`, `BUG:`).
    Fixme,
    /// Temporary workaround or fragile code (`HACK:`).
    Hack,
    /// Caution or edge-case warning (`WARN:`, `WARNING:`).
    Warn,
    /// Performance optimization note (`PERF:`, `OPTIM:`).
    Perf,
    /// Informational note or explanation (`NOTE:`, `INFO:`).
    Note,
}

impl TodoKind {
    /// Returns the canonical uppercase tag string for this category.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Todo => "TODO",
            Self::Fixme => "FIXME",
            Self::Hack => "HACK",
            Self::Warn => "WARN",
            Self::Perf => "PERF",
            Self::Note => "NOTE",
        }
    }

    /// Returns a semantic hex color suitable for badges and inline comment highlights.
    #[must_use]
    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Fixme => "#DC2626",
            Self::Warn => "#FBBF24",
            Self::Hack => "#F97316",
            Self::Todo => "#2563EB",
            Self::Perf => "#7C3AED",
            Self::Note => "#10B981",
        }
    }

    /// Returns a severity ordering rank where lower values indicate higher urgency
    /// (`Fixme = 0`, `Warn = 1`, `Hack = 2`, `Todo = 3`, `Perf = 4`, `Note = 5`).
    #[must_use]
    pub const fn severity_rank(self) -> u8 {
        match self {
            Self::Fixme => 0,
            Self::Warn => 1,
            Self::Hack => 2,
            Self::Todo => 3,
            Self::Perf => 4,
            Self::Note => 5,
        }
    }
}

/// A single structured comment annotation discovered in a buffer or workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoCommentMatch {
    /// Normalized annotation category.
    pub kind: TodoKind,
    /// Zero-based line index where the tag begins.
    pub line: u32,
    /// Zero-based character column where the tag begins.
    pub col: u32,
    /// Inclusive starting byte offset of the tag within the source text.
    pub byte_start: usize,
    /// Exclusive ending byte offset of the comment message on that line.
    pub byte_end: usize,
    /// Exclusive byte offset immediately after the tag (including optional `(scope)` and `:`).
    pub tag_byte_end: usize,
    /// Trimmed annotation message text following the tag.
    pub text: String,
    /// Absolute file path when produced by [`scan_workspace_todos`].
    pub file_path: Option<PathBuf>,
    /// Workspace-relative file path normalized with `/` when produced by [`scan_workspace_todos`].
    pub rel_path: Option<String>,
}

/// Recognized uppercase comment tag aliases mapped to [`TodoKind`].
const TAG_ALIASES: &[(&str, TodoKind)] = &[
    ("WARNING", TodoKind::Warn),
    ("FIXME", TodoKind::Fixme),
    ("OPTIM", TodoKind::Perf),
    ("TODO", TodoKind::Todo),
    ("HACK", TodoKind::Hack),
    ("WARN", TodoKind::Warn),
    ("PERF", TodoKind::Perf),
    ("NOTE", TodoKind::Note),
    ("INFO", TodoKind::Note),
    ("BUG", TodoKind::Fixme),
];

/// Scans `text` for structured comment annotations (`TODO:`, `FIXME:`, `BUG:`, `HACK:`,
/// `WARN:`, `WARNING:`, `PERF:`, `OPTIM:`, `NOTE:`, `INFO:`).
///
/// Recognizes single-line comments (`//`, `#`, `--`, `%`, `;`) as well as single-line
/// and multi-line `/* ... */` block comments while ignoring comment markers inside
/// double-quoted string literals.
#[must_use]
pub fn scan_buffer_todos(text: &str) -> Vec<TodoCommentMatch> {
    let mut matches = Vec::new();
    let mut in_block_comment = false;
    let mut line_start_byte = 0usize;
    let mut line_idx = 0u32;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let comment_ranges = extract_comment_ranges(line, &mut in_block_comment);

        for (c_start, c_end) in comment_ranges {
            let comment_slice = &line[c_start..c_end];
            if let Some(found) =
                parse_todo_in_comment_slice(line, line_start_byte, line_idx, c_start, comment_slice)
            {
                matches.push(found);
            }
        }

        line_start_byte += raw_line.len() + 1;
        line_idx = line_idx.saturating_add(1);
    }

    matches
}

/// Extracts `(start, end)` byte slices of comment bodies on a single line,
/// updating `in_block_comment` across lines.
fn extract_comment_ranges(line: &str, in_block_comment: &mut bool) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut ranges = Vec::new();
    let mut i = 0usize;
    let mut in_double_quote = false;

    while i < len {
        if *in_block_comment {
            let start = i;
            if let Some(rel_close) = line[i..].find("*/") {
                let end = i + rel_close;
                ranges.push((start, end));
                i = end + 2;
                *in_block_comment = false;
            } else {
                ranges.push((start, len));
                break;
            }
            continue;
        }

        let b = bytes[i];
        if in_double_quote {
            if b == b'\\' && i + 1 < len {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double_quote = false;
            }
            i += 1;
            continue;
        }

        match b {
            b'"' => {
                in_double_quote = true;
                i += 1;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                ranges.push((i + 2, len));
                break;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
                let content_start = i + 2;
                if let Some(rel_close) = line[content_start..].find("*/") {
                    let content_end = content_start + rel_close;
                    ranges.push((content_start, content_end));
                    i = content_end + 2;
                } else {
                    ranges.push((content_start, len));
                    *in_block_comment = true;
                    break;
                }
            }
            b'-' if i + 1 < len && bytes[i + 1] == b'-' => {
                ranges.push((i + 2, len));
                break;
            }
            b'#' | b'%' | b';' => {
                ranges.push((i + 1, len));
                break;
            }
            _ => {
                i += 1;
            }
        }
    }

    ranges
}

fn parse_todo_in_comment_slice(
    line: &str,
    line_start_byte: usize,
    line_idx: u32,
    comment_start_in_line: usize,
    comment_slice: &str,
) -> Option<TodoCommentMatch> {
    let trimmed_comment = comment_slice.trim_end();
    let comment_bytes = trimmed_comment.as_bytes();
    let len = comment_bytes.len();
    let mut i = 0usize;

    while i < len {
        // Ensure we are at a valid UTF-8 boundary and not mid-identifier.
        if !trimmed_comment.is_char_boundary(i) {
            i += 1;
            continue;
        }

        let prev_is_boundary = i == 0
            || !trimmed_comment[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');

        if prev_is_boundary {
            let rest = &trimmed_comment[i..];
            for &(alias, kind) in TAG_ALIASES {
                if let Some(after_alias) = rest.strip_prefix(alias)
                    && let Some(colon_offset) = match_optional_scope_and_colon(after_alias)
                {
                    let local_tag_start = comment_start_in_line + i;
                    let local_tag_end = local_tag_start + alias.len() + colon_offset;
                    let local_comment_end = comment_start_in_line + trimmed_comment.len();

                    let col =
                        u32::try_from(line[..local_tag_start].chars().count()).unwrap_or(u32::MAX);
                    let msg = line[local_tag_end..local_comment_end].trim().to_owned();

                    return Some(TodoCommentMatch {
                        kind,
                        line: line_idx,
                        col,
                        byte_start: line_start_byte + local_tag_start,
                        byte_end: line_start_byte + local_comment_end,
                        tag_byte_end: line_start_byte + local_tag_end,
                        text: msg,
                        file_path: None,
                        rel_path: None,
                    });
                }
            }
        }

        i += 1;
    }

    None
}

/// Matches either `:` directly or `(<scope>):` immediately after a tag keyword,
/// returning the exclusive byte offset right after `:`.
fn match_optional_scope_and_colon(after_alias: &str) -> Option<usize> {
    if after_alias.starts_with(':') {
        return Some(1);
    }
    if let Some(inside) = after_alias.strip_prefix('(') {
        let close = inside.find(')')?;
        let scope = &inside[..close];
        if !scope.is_empty()
            && scope.len() <= 40
            && !scope.contains('\n')
            && inside[close + 1..].starts_with(':')
        {
            return Some(1 + close + 1 + 1);
        }
    }
    None
}

/// Scans workspace text files under `root` for structured TODO/FIXME/HACK/WARN/PERF/NOTE comments.
///
/// Skips `.git`, `target`, `node_modules`, `.ecclesia`, `dist`, binary files, and
/// files larger than 2 MiB. Populates `file_path` and `rel_path` on every returned
/// match and stops once `max_matches` annotations have been collected.
#[must_use]
pub fn scan_workspace_todos(root: &Path, max_matches: usize) -> Vec<TodoCommentMatch> {
    if max_matches == 0 || !root.is_dir() {
        return Vec::new();
    }

    let mut all_matches = Vec::new();

    walk_workspace_text_files(root, Some(MAX_TODO_FILE_BYTES), |entry| {
        let Ok(content) = fs::read_to_string(&entry.abs_path) else {
            return true;
        };

        for mut item in scan_buffer_todos(&content) {
            item.file_path = Some(entry.abs_path.clone());
            item.rel_path = Some(entry.rel_path.clone());
            all_matches.push(item);
            if all_matches.len() >= max_matches {
                return false;
            }
        }

        true
    });

    all_matches
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_todo_comments_{label}_{}_{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn todo_kind_metadata_and_severity_ordering() {
        assert_eq!(TodoKind::Todo.tag(), "TODO");
        assert_eq!(TodoKind::Fixme.tag(), "FIXME");
        assert_eq!(TodoKind::Hack.tag(), "HACK");
        assert_eq!(TodoKind::Warn.tag(), "WARN");
        assert_eq!(TodoKind::Perf.tag(), "PERF");
        assert_eq!(TodoKind::Note.tag(), "NOTE");

        for kind in [
            TodoKind::Todo,
            TodoKind::Fixme,
            TodoKind::Hack,
            TodoKind::Warn,
            TodoKind::Perf,
            TodoKind::Note,
        ] {
            assert!(kind.color_hex().starts_with('#'));
            assert_eq!(kind.color_hex().len(), 7);
        }

        assert!(TodoKind::Fixme.severity_rank() < TodoKind::Warn.severity_rank());
        assert!(TodoKind::Warn.severity_rank() < TodoKind::Hack.severity_rank());
        assert!(TodoKind::Hack.severity_rank() < TodoKind::Todo.severity_rank());
        assert!(TodoKind::Todo.severity_rank() < TodoKind::Perf.severity_rank());
        assert!(TodoKind::Perf.severity_rank() < TodoKind::Note.severity_rank());
    }

    #[test]
    fn scan_buffer_recognizes_all_tags_comment_styles_and_byte_offsets() {
        let src = concat!(
            "// TODO: wire picker keybinding\n",
            "# FIXME(parser): handle empty input\n",
            "-- BUG: off by one\n",
            "/* HACK: fallback path */\n",
            "% WARNING: deprecated macro\n",
            "; PERF: cache compiled regex\n",
            "/*\n",
            " * OPTIM: reuse scratch buffer\n",
            " * INFO: see RFC 42\n",
            " */\n",
            "// NOTE: plain note\n",
            "let url = \"https://example.com // TODO: ignore inside string\";\n",
            "// MYTODO: ignore partial word\n",
        );

        let hits = scan_buffer_todos(src);
        let kinds: Vec<TodoKind> = hits.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TodoKind::Todo,
                TodoKind::Fixme,
                TodoKind::Fixme,
                TodoKind::Hack,
                TodoKind::Warn,
                TodoKind::Perf,
                TodoKind::Perf,
                TodoKind::Note,
                TodoKind::Note,
            ]
        );

        // Verify exact byte offsets and line/col coordinates on first two hits.
        assert_eq!(hits[0].line, 0);
        assert_eq!(hits[0].col, 3);
        assert_eq!(&src[hits[0].byte_start..hits[0].tag_byte_end], "TODO:");
        assert_eq!(hits[0].text, "wire picker keybinding");
        assert_eq!(
            &src[hits[0].byte_start..hits[0].byte_end],
            "TODO: wire picker keybinding"
        );

        assert_eq!(hits[1].line, 1);
        assert_eq!(hits[1].col, 2);
        assert_eq!(
            &src[hits[1].byte_start..hits[1].tag_byte_end],
            "FIXME(parser):"
        );
        assert_eq!(hits[1].text, "handle empty input");

        // Block comment closes cleanly and strips trailing `*/`.
        assert_eq!(hits[3].text, "fallback path");
        assert_eq!(
            &src[hits[3].byte_start..hits[3].byte_end],
            "HACK: fallback path"
        );

        // CRLF line endings preserve exact byte offsets.
        let crlf = "let a = 1;\r\n// WARN: crlf check\r\n";
        let crlf_hits = scan_buffer_todos(crlf);
        assert_eq!(crlf_hits.len(), 1);
        assert_eq!(crlf_hits[0].line, 1);
        assert_eq!(
            &crlf[crlf_hits[0].byte_start..crlf_hits[0].byte_end],
            "WARN: crlf check"
        );
    }

    #[test]
    fn scan_workspace_todos_collects_across_files_and_respects_limit() {
        let root = make_temp_dir("workspace");
        fs::create_dir_all(root.join("src")).expect("src dir");
        fs::create_dir_all(root.join("node_modules")).expect("nm dir");

        fs::write(
            root.join("src/a.rs"),
            "// TODO: first item\n// WARN: second item\n",
        )
        .expect("write a.rs");
        fs::write(root.join("src/b.py"), "# FIXME: third item\n").expect("write b.py");
        fs::write(root.join("node_modules/x.js"), "// TODO: skip me\n").expect("write nm");

        let all = scan_workspace_todos(&root, 10);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].rel_path.as_deref(), Some("src/a.rs"));
        assert!(
            all[0]
                .file_path
                .as_ref()
                .is_some_and(|p| p.ends_with("a.rs"))
        );
        assert_eq!(all[2].rel_path.as_deref(), Some("src/b.py"));
        assert_eq!(all[2].kind, TodoKind::Fixme);

        let limited = scan_workspace_todos(&root, 2);
        assert_eq!(limited.len(), 2);

        let _ = fs::remove_dir_all(&root);
    }
}
