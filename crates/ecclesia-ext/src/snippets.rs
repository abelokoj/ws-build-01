//! Recursive-descent VS Code / TextMate JSON snippet parser and expander.
//!
//! Supports numbered tabstops (`$1`, `$0`), nested placeholders (`${1:default}`),
//! choice lists (`${1|alpha,beta,gamma|}`), built-in variables (`$TM_FILENAME`,
//! `$TM_FILENAME_BASE`, `$TM_LINE_NUMBER`, `$CURRENT_YEAR`, `$CLIPBOARD`, etc.),
//! mirrored tabstops, and escaped literals (`\$`, `\}`, `\\`).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::vscode_theme::strip_jsonc;

/// Maximum nesting depth permitted for snippet placeholders and variable defaults.
const MAX_SNIPPET_DEPTH: usize = 64;

/// Maximum expanded output length in bytes for [`expand_snippet`].
const MAX_EXPANDED_SNIPPET_BYTES: usize = 256 * 1024;

/// One snippet definition parsed from a VS Code `*.json` / `*.code-snippets` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetDefinition {
    /// Human-readable snippet entry name (the JSON object key).
    pub name: String,
    /// One or more completion trigger prefixes.
    pub prefixes: Vec<String>,
    /// Joined snippet template body (`\n`-delimited).
    pub body: String,
    /// Optional human-readable description shown in completion popups.
    pub description: Option<String>,
    /// Optional comma-separated language scopes (for `.code-snippets` files).
    pub scope: Option<String>,
}

/// Editor environment context used to resolve built-in snippet variables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetContext {
    /// Current file name including extension (`$TM_FILENAME`).
    pub tm_filename: Option<String>,
    /// Current file stem without extension (`$TM_FILENAME_BASE`); auto-derived from
    /// `tm_filename` when `None`.
    pub tm_filename_base: Option<String>,
    /// Full file path (`$TM_FILEPATH`).
    pub tm_filepath: Option<String>,
    /// Parent directory path (`$TM_DIRECTORY`).
    pub tm_directory: Option<String>,
    /// Currently selected text (`$TM_SELECTED_TEXT`).
    pub tm_selected_text: Option<String>,
    /// Full text of the active line (`$TM_CURRENT_LINE`).
    pub tm_current_line: Option<String>,
    /// Word under cursor (`$TM_CURRENT_WORD`).
    pub tm_current_word: Option<String>,
    /// Zero-based line index (`$TM_LINE_INDEX`).
    pub tm_line_index: usize,
    /// One-based line number (`$TM_LINE_NUMBER`).
    pub tm_line_number: usize,
    /// Four-digit current year (`$CURRENT_YEAR`).
    pub current_year: Option<String>,
    /// Two-digit current year (`$CURRENT_YEAR_SHORT`).
    pub current_year_short: Option<String>,
    /// Two-digit month (`$CURRENT_MONTH`).
    pub current_month: Option<String>,
    /// Two-digit day of month (`$CURRENT_DATE`).
    pub current_date: Option<String>,
    /// Clipboard text (`$CLIPBOARD`).
    pub clipboard: Option<String>,
    /// Additional user- or language-supplied snippet variables.
    pub custom_vars: BTreeMap<String, String>,
}

impl Default for SnippetContext {
    fn default() -> Self {
        Self {
            tm_filename: None,
            tm_filename_base: None,
            tm_filepath: None,
            tm_directory: None,
            tm_selected_text: None,
            tm_current_line: None,
            tm_current_word: None,
            tm_line_index: 0,
            tm_line_number: 1,
            current_year: None,
            current_year_short: None,
            current_month: None,
            current_date: None,
            clipboard: None,
            custom_vars: BTreeMap::new(),
        }
    }
}

impl SnippetContext {
    /// Creates an empty snippet context with 1-based line number `1`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolves a built-in or custom VS Code snippet variable name.
    #[must_use]
    pub fn resolve_var(&self, name: &str) -> Option<String> {
        match name {
            "TM_FILENAME" => self.tm_filename.clone(),
            "TM_FILENAME_BASE" => self.tm_filename_base.clone().or_else(|| {
                self.tm_filename.as_deref().and_then(|file| {
                    Path::new(file)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(ToOwned::to_owned)
                })
            }),
            "TM_FILEPATH" => self.tm_filepath.clone(),
            "TM_DIRECTORY" => self.tm_directory.clone(),
            "TM_SELECTED_TEXT" => self.tm_selected_text.clone(),
            "TM_CURRENT_LINE" => self.tm_current_line.clone(),
            "TM_CURRENT_WORD" => self.tm_current_word.clone(),
            "TM_LINE_INDEX" => Some(self.tm_line_index.to_string()),
            "TM_LINE_NUMBER" => Some(self.tm_line_number.to_string()),
            "CURRENT_YEAR" => self.current_year.clone(),
            "CURRENT_YEAR_SHORT" => self.current_year_short.clone(),
            "CURRENT_MONTH" => self.current_month.clone(),
            "CURRENT_DATE" => self.current_date.clone(),
            "CLIPBOARD" => self.clipboard.clone(),
            other => self.custom_vars.get(other).cloned(),
        }
    }
}

/// Byte span of one interactive tabstop inside [`ExpandedSnippet::text`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabstopSpan {
    /// Tabstop index (`1, 2, ...` for interactive stops; `0` for final cursor exit).
    pub index: u32,
    /// Inclusive UTF-8 byte start offset in [`ExpandedSnippet::text`].
    pub start: usize,
    /// Exclusive UTF-8 byte end offset in [`ExpandedSnippet::text`].
    pub end: usize,
    /// Allowed choice items for `${n|a,b,c|}` choice tabstops (empty otherwise).
    pub choices: Vec<String>,
}

/// Result of expanding a TextMate / VS Code snippet template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpandedSnippet {
    /// Fully expanded text ready for buffer insertion.
    pub text: String,
    /// Interactive tabstops sorted in tab navigation order (`1, 2, ..., 0`).
    pub tabstops: Vec<TabstopSpan>,
}

/// One grouped interactive tabstop inside an active [`SnippetSession`].
///
/// Mirrored occurrences sharing the same tabstop `index` are stored together in `ranges`
/// in ascending buffer byte order, where `ranges[0]` is the primary editable span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveTabstop {
    /// Tabstop index (`1, 2, ...` for interactive stops; `0` for final cursor exit).
    pub index: u32,
    /// Document-absolute `(start_byte, end_byte)` UTF-8 spans for this tabstop and its mirrors.
    pub ranges: Vec<(usize, usize)>,
    /// Allowed choice items for `${n|a,b,c|}` choice tabstops (empty otherwise).
    pub choices: Vec<String>,
}

/// Pure-Rust interactive tabstop session state machine for an inserted snippet.
///
/// Tracks document-absolute byte ranges across edits, supports forward (`Tab`) and
/// backward (`Shift+Tab`) navigation, and synchronizes mirrored tabstops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetSession {
    /// Document byte offset where the expanded snippet text was inserted.
    pub origin_byte: usize,
    /// Grouped tabstops ordered for Tab navigation (`1, 2, ..., 0`).
    pub stops: Vec<ActiveTabstop>,
    /// Index of the active entry in [`Self::stops`] (`stops.len()` once cancelled/exhausted).
    pub active_idx: usize,
}

impl SnippetSession {
    /// Constructs a new interactive session from an [`ExpandedSnippet`] inserted at `origin_byte`.
    ///
    /// Shifts all [`TabstopSpan`] byte ranges by `origin_byte`, groups spans with identical
    /// `index` in Tab order (`1, 2, ..., 0`), and appends a synthetic `$0` stop at
    /// `origin_byte + expanded.text.len()` if `$0` was omitted.
    #[must_use]
    pub fn from_expanded(origin_byte: usize, expanded: &ExpandedSnippet) -> Self {
        let mut grouped: BTreeMap<u32, ActiveTabstop> = BTreeMap::new();

        for span in &expanded.tabstops {
            let order_key = if span.index == 0 {
                u32::MAX
            } else {
                span.index
            };
            let abs_start = origin_byte.saturating_add(span.start);
            let abs_end = origin_byte.saturating_add(span.end);
            let entry = grouped.entry(order_key).or_insert_with(|| ActiveTabstop {
                index: span.index,
                ranges: Vec::new(),
                choices: Vec::new(),
            });
            entry.ranges.push((abs_start, abs_end));
            if entry.choices.is_empty() && !span.choices.is_empty() {
                entry.choices.clone_from(&span.choices);
            }
        }

        let mut stops: Vec<ActiveTabstop> = grouped.into_values().collect();
        for stop in &mut stops {
            stop.ranges.sort_unstable();
        }

        if !stops.iter().any(|stop| stop.index == 0) {
            let end_byte = origin_byte.saturating_add(expanded.text.len());
            stops.push(ActiveTabstop {
                index: 0,
                ranges: vec![(end_byte, end_byte)],
                choices: Vec::new(),
            });
        }

        Self {
            origin_byte,
            stops,
            active_idx: 0,
        }
    }

    /// Returns the currently focused [`ActiveTabstop`], if the session has not been cancelled
    /// or stepped past the final stop.
    #[must_use]
    pub fn active_stop(&self) -> Option<&ActiveTabstop> {
        self.stops.get(self.active_idx)
    }

    /// Returns the document-absolute `(start_byte, end_byte)` range of the primary span
    /// for the current tabstop.
    #[must_use]
    pub fn primary_range(&self) -> Option<(usize, usize)> {
        self.active_stop()?.ranges.first().copied()
    }

    /// Returns `true` while the session is focused on an interactive tabstop (before `$0`
    /// is reached or [`Self::cancel`] is called).
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active_stop().is_some_and(|stop| stop.index != 0)
    }

    /// Returns `true` when `byte_offset` lies within any range of the current tabstop.
    #[must_use]
    pub fn contains_cursor(&self, byte_offset: usize) -> bool {
        self.active_stop().is_some_and(|stop| {
            stop.ranges
                .iter()
                .any(|&(start, end)| byte_offset >= start && byte_offset <= end)
        })
    }

    /// Advances to the next tabstop in Tab order and returns its primary byte range.
    ///
    /// Once the final `$0` stop is reached, its primary range is returned for final cursor
    /// placement and [`Self::is_active`] becomes `false`. Subsequent calls return `None`.
    pub fn next_tabstop(&mut self) -> Option<(usize, usize)> {
        if !self.is_active() {
            self.active_idx = self.stops.len();
            return None;
        }
        self.active_idx = self.active_idx.saturating_add(1);
        self.primary_range()
    }

    /// Moves back to the previous tabstop (`Shift+Tab`) and returns its primary byte range.
    ///
    /// Returns `None` if the session is inactive or already at the first tabstop.
    pub fn prev_tabstop(&mut self) -> Option<(usize, usize)> {
        if !self.is_active() || self.active_idx == 0 {
            return None;
        }
        self.active_idx -= 1;
        self.primary_range()
    }

    /// Adjusts all tracked tabstop ranges for a buffer edit replacing
    /// `edit_start..(edit_start + old_len)` with `new_len` bytes.
    ///
    /// Returns any mirrored secondary ranges `(start, end)` belonging to the active tabstop
    /// when the edit occurred inside the active stop's primary range, ordered in descending
    /// byte offset order so callers can apply mirror replacements without shifting earlier offsets.
    pub fn apply_buffer_edit(
        &mut self,
        edit_start: usize,
        old_len: usize,
        new_len: usize,
    ) -> Vec<(usize, usize)> {
        let edit_end = edit_start.saturating_add(old_len);

        if edit_end <= self.origin_byte {
            self.origin_byte = shift_offset(self.origin_byte, old_len, new_len);
        } else if edit_start < self.origin_byte {
            self.origin_byte = edit_start;
        }

        let edited_active_primary = self
            .stops
            .get(self.active_idx)
            .and_then(|stop| stop.ranges.first().copied())
            .is_some_and(|(start, end)| edit_start >= start && edit_end <= end);

        for (idx, stop) in self.stops.iter_mut().enumerate() {
            let is_active_stop = idx == self.active_idx;
            for range in &mut stop.ranges {
                *range = adjust_tabstop_range(
                    range.0,
                    range.1,
                    edit_start,
                    old_len,
                    new_len,
                    is_active_stop,
                );
            }
        }

        if !edited_active_primary {
            return Vec::new();
        }

        let mut mirrors: Vec<(usize, usize)> = self
            .stops
            .get(self.active_idx)
            .map(|stop| stop.ranges.iter().skip(1).copied().collect())
            .unwrap_or_default();
        mirrors.sort_unstable_by(|a, b| b.cmp(a));
        mirrors
    }

    /// Synchronizes all mirrored ranges of the active tabstop to `primary_text` and updates
    /// internal session ranges to reflect the resulting buffer state.
    ///
    /// Returns `(start_byte, end_byte, replacement)` edits ordered in descending byte offset
    /// order for direct application to the document buffer.
    pub fn sync_active_mirrors(&mut self, primary_text: &str) -> Vec<(usize, usize, String)> {
        let Some(stop) = self.stops.get(self.active_idx) else {
            return Vec::new();
        };
        if stop.ranges.len() <= 1 {
            return Vec::new();
        }

        let mut mirrors: Vec<(usize, usize)> = stop.ranges.iter().skip(1).copied().collect();
        mirrors.sort_unstable_by(|a, b| b.cmp(a));

        let mut edits = Vec::with_capacity(mirrors.len());
        let new_len = primary_text.len();
        for (start, end) in mirrors {
            let old_len = end.saturating_sub(start);
            edits.push((start, end, primary_text.to_owned()));
            let _ = self.apply_buffer_edit(start, old_len, new_len);
        }
        edits
    }

    /// Cancels the active snippet session, clearing tabstop navigation.
    pub fn cancel(&mut self) {
        self.active_idx = self.stops.len();
    }
}

fn shift_offset(offset: usize, old_len: usize, new_len: usize) -> usize {
    if new_len >= old_len {
        offset.saturating_add(new_len - old_len)
    } else {
        offset.saturating_sub(old_len - new_len)
    }
}

fn adjust_tabstop_range(
    start: usize,
    end: usize,
    edit_start: usize,
    old_len: usize,
    new_len: usize,
    is_active_stop: bool,
) -> (usize, usize) {
    let edit_end = edit_start.saturating_add(old_len);
    let new_edit_end = edit_start.saturating_add(new_len);

    // Edit completely contained inside (or exact replacement of) the active stop.
    if is_active_stop && edit_start >= start && edit_end <= end {
        return (start, shift_offset(end, old_len, new_len));
    }

    // Edit inside a surrounding non-active stop (e.g. outer placeholder around an inner stop).
    if !is_active_stop
        && start < end
        && edit_start >= start
        && edit_end <= end
        && ((edit_start > start && edit_end < end)
            || (old_len > 0 && !(edit_start == start && edit_end == end)))
    {
        return (start, shift_offset(end, old_len, new_len));
    }

    // Edit is completely before this range (or at start boundary of a non-active range).
    if edit_end <= start {
        return (
            shift_offset(start, old_len, new_len),
            shift_offset(end, old_len, new_len),
        );
    }

    // Edit is completely after this range (or at end boundary of a non-active range).
    if edit_start >= end {
        return (start, end);
    }

    // Edit completely engulfs this range.
    if edit_start <= start && edit_end >= end {
        return if is_active_stop {
            (edit_start, new_edit_end)
        } else {
            (edit_start, edit_start)
        };
    }

    // Edit overlaps the leading edge of this range.
    if edit_start < start && edit_end > start && edit_end <= end {
        let remaining = end - edit_end;
        return (new_edit_end, new_edit_end.saturating_add(remaining));
    }

    // Edit overlaps the trailing edge of this range.
    (start, edit_start)
}

/// Errors returned while parsing a VS Code snippets JSONC document.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SnippetParseError {
    /// The JSONC document failed to parse.
    #[error("failed to parse VS Code snippets JSONC: {0}")]
    JsonParse(String),
    /// The root JSON value was not an object.
    #[error("VS Code snippets root must be a JSON object")]
    InvalidRoot,
    /// A snippet entry did not specify a valid string or string-array `body`.
    #[error("snippet `{snippet}` is missing a valid `body` field")]
    MissingBody {
        /// Name of the malformed snippet entry.
        snippet: String,
    },
}

/// Parses a VS Code JSON / JSONC snippet file into [`SnippetDefinition`] entries.
///
/// Supports `//` and `/* */` comments, trailing commas, single or multi-element `prefix`
/// fields, and string or string-array `body` fields.
///
/// # Errors
///
/// Returns [`SnippetParseError`] when the input is invalid JSONC, lacks a root object, or
/// contains a snippet entry without a valid `body`.
pub fn parse_vscode_snippets_json(
    jsonc: &str,
) -> Result<Vec<SnippetDefinition>, SnippetParseError> {
    let clean = strip_jsonc(jsonc);
    let root: Value =
        serde_json::from_str(&clean).map_err(|e| SnippetParseError::JsonParse(e.to_string()))?;
    let Some(obj) = root.as_object() else {
        return Err(SnippetParseError::InvalidRoot);
    };

    let mut snippets = Vec::with_capacity(obj.len());
    for (name, value) in obj {
        let Some(entry) = value.as_object() else {
            return Err(SnippetParseError::MissingBody {
                snippet: name.clone(),
            });
        };

        let prefixes = match entry.get("prefix") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect(),
            _ => Vec::new(),
        };

        let body = match entry.get("body") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(lines)) => {
                let mut joined = String::new();
                for (idx, line) in lines.iter().enumerate() {
                    let Some(s) = line.as_str() else {
                        return Err(SnippetParseError::MissingBody {
                            snippet: name.clone(),
                        });
                    };
                    if idx > 0 {
                        joined.push('\n');
                    }
                    joined.push_str(s);
                }
                joined
            }
            _ => {
                return Err(SnippetParseError::MissingBody {
                    snippet: name.clone(),
                });
            }
        };

        let description = match entry.get("description") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Array(lines)) => {
                let collected: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
                if collected.is_empty() {
                    None
                } else {
                    Some(collected.join("\n"))
                }
            }
            _ => None,
        };

        let scope = entry
            .get("scope")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);

        snippets.push(SnippetDefinition {
            name: name.clone(),
            prefixes,
            body,
            description,
            scope,
        });
    }

    Ok(snippets)
}

#[derive(Debug, Clone)]
enum SnippetNode {
    Text(String),
    Tabstop(u32),
    Placeholder {
        index: u32,
        children: Vec<SnippetNode>,
    },
    Choice {
        index: u32,
        options: Vec<String>,
    },
    Variable {
        name: String,
        default: Option<Vec<SnippetNode>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopAt {
    EndOfInput,
    CloseBrace,
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            depth: 0,
        }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek_byte(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn next_char(&mut self) -> Option<char> {
        let ch = self.rest().chars().next()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn parse_nodes(&mut self, stop: StopAt) -> Vec<SnippetNode> {
        let mut nodes = Vec::new();
        let mut text_buf = String::new();

        while let Some(b) = self.peek_byte() {
            if stop == StopAt::CloseBrace && b == b'}' {
                break;
            }

            if b == b'\\' {
                self.pos += 1;
                if let Some(escaped) = self.next_char() {
                    match escaped {
                        '$' | '}' | '\\' => text_buf.push(escaped),
                        other => {
                            text_buf.push('\\');
                            text_buf.push(other);
                        }
                    }
                } else {
                    text_buf.push('\\');
                }
                continue;
            }

            if b == b'$' {
                let saved = self.pos;
                if let Some(node) = self.try_parse_dollar() {
                    if !text_buf.is_empty() {
                        nodes.push(SnippetNode::Text(std::mem::take(&mut text_buf)));
                    }
                    nodes.push(node);
                    continue;
                }
                self.pos = saved + 1;
                text_buf.push('$');
                continue;
            }

            if let Some(ch) = self.next_char() {
                text_buf.push(ch);
            }
        }

        if !text_buf.is_empty() {
            nodes.push(SnippetNode::Text(text_buf));
        }
        nodes
    }

    fn try_parse_dollar(&mut self) -> Option<SnippetNode> {
        if self.peek_byte() != Some(b'$') {
            return None;
        }
        self.pos += 1;

        match self.peek_byte()? {
            b'{' => self.try_parse_braced(),
            b'0'..=b'9' => {
                let index = self.parse_u32()?;
                Some(SnippetNode::Tabstop(index))
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let name = self.parse_ident()?;
                Some(SnippetNode::Variable {
                    name,
                    default: None,
                })
            }
            _ => None,
        }
    }

    fn try_parse_braced(&mut self) -> Option<SnippetNode> {
        if self.peek_byte() != Some(b'{') || self.depth >= MAX_SNIPPET_DEPTH {
            return None;
        }
        self.pos += 1;

        match self.peek_byte()? {
            b'0'..=b'9' => {
                let index = self.parse_u32()?;
                match self.peek_byte()? {
                    b'}' => {
                        self.pos += 1;
                        Some(SnippetNode::Tabstop(index))
                    }
                    b':' => {
                        self.pos += 1;
                        self.depth += 1;
                        let children = self.parse_nodes(StopAt::CloseBrace);
                        self.depth -= 1;
                        if self.peek_byte() != Some(b'}') {
                            return None;
                        }
                        self.pos += 1;
                        Some(SnippetNode::Placeholder { index, children })
                    }
                    b'|' => {
                        self.pos += 1;
                        let options = self.parse_choice_items()?;
                        if self.peek_byte() != Some(b'}') {
                            return None;
                        }
                        self.pos += 1;
                        Some(SnippetNode::Choice { index, options })
                    }
                    _ => None,
                }
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let name = self.parse_ident()?;
                match self.peek_byte()? {
                    b'}' => {
                        self.pos += 1;
                        Some(SnippetNode::Variable {
                            name,
                            default: None,
                        })
                    }
                    b':' => {
                        self.pos += 1;
                        self.depth += 1;
                        let default_nodes = self.parse_nodes(StopAt::CloseBrace);
                        self.depth -= 1;
                        if self.peek_byte() != Some(b'}') {
                            return None;
                        }
                        self.pos += 1;
                        Some(SnippetNode::Variable {
                            name,
                            default: Some(default_nodes),
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn parse_choice_items(&mut self) -> Option<Vec<String>> {
        let mut options = Vec::new();
        let mut current = String::new();

        while let Some(b) = self.peek_byte() {
            match b {
                b'\\' => {
                    self.pos += 1;
                    let escaped = self.next_char()?;
                    match escaped {
                        ',' | '|' | '\\' | '}' => current.push(escaped),
                        other => {
                            current.push('\\');
                            current.push(other);
                        }
                    }
                }
                b',' => {
                    self.pos += 1;
                    options.push(std::mem::take(&mut current));
                }
                b'|' => {
                    self.pos += 1;
                    options.push(current);
                    return Some(options);
                }
                _ => {
                    let ch = self.next_char()?;
                    current.push(ch);
                }
            }
        }

        None
    }

    fn parse_u32(&mut self) -> Option<u32> {
        let start = self.pos;
        while matches!(self.peek_byte(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        self.src[start..self.pos].parse::<u32>().ok()
    }

    fn parse_ident(&mut self) -> Option<String> {
        let start = self.pos;
        while matches!(
            self.peek_byte(),
            Some(b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_')
        ) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        Some(self.src[start..self.pos].to_owned())
    }
}

/// Expands a VS Code / TextMate snippet template against `ctx`.
///
/// Resolves nested placeholders, choice lists, built-in variables, mirrored tabstops,
/// and escape sequences, returning the expanded text and tabstops ordered for editor
/// Tab navigation (`1, 2, ..., 0`).
#[must_use]
pub fn expand_snippet(template: &str, ctx: &SnippetContext) -> ExpandedSnippet {
    let mut parser = Parser::new(template);
    let ast = parser.parse_nodes(StopAt::EndOfInput);

    let mut default_mirrors = BTreeMap::new();
    collect_placeholder_defaults(&ast, ctx, 0, &mut default_mirrors);

    let mut text = String::with_capacity(template.len().min(MAX_EXPANDED_SNIPPET_BYTES));
    let mut tabstops = Vec::new();
    render_nodes(&ast, ctx, &default_mirrors, 0, &mut text, &mut tabstops);

    tabstops.sort_by_key(|span| {
        let order = if span.index == 0 {
            u32::MAX
        } else {
            span.index
        };
        (order, span.start, span.end)
    });

    ExpandedSnippet { text, tabstops }
}

fn push_str_bounded(out: &mut String, s: &str) {
    let remaining = MAX_EXPANDED_SNIPPET_BYTES.saturating_sub(out.len());
    if remaining == 0 {
        return;
    }
    if s.len() <= remaining {
        out.push_str(s);
    } else {
        let mut cut = remaining;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        out.push_str(&s[..cut]);
    }
}

fn collect_placeholder_defaults(
    nodes: &[SnippetNode],
    ctx: &SnippetContext,
    depth: usize,
    defaults: &mut BTreeMap<u32, String>,
) {
    if depth > MAX_SNIPPET_DEPTH {
        return;
    }
    for node in nodes {
        match node {
            SnippetNode::Placeholder { index, children } => {
                collect_placeholder_defaults(children, ctx, depth + 1, defaults);
                if !defaults.contains_key(index) {
                    let mut preview = String::new();
                    render_preview(children, ctx, depth + 1, &mut preview);
                    defaults.insert(*index, preview);
                }
            }
            SnippetNode::Choice { index, options } => {
                if !defaults.contains_key(index)
                    && let Some(first) = options.first()
                {
                    let mut bounded = String::new();
                    push_str_bounded(&mut bounded, first);
                    defaults.insert(*index, bounded);
                }
            }
            SnippetNode::Variable {
                default: Some(children),
                ..
            } => {
                collect_placeholder_defaults(children, ctx, depth + 1, defaults);
            }
            SnippetNode::Text(_) | SnippetNode::Tabstop(_) | SnippetNode::Variable { .. } => {}
        }
    }
}

fn render_preview(nodes: &[SnippetNode], ctx: &SnippetContext, depth: usize, out: &mut String) {
    if depth > MAX_SNIPPET_DEPTH || out.len() >= MAX_EXPANDED_SNIPPET_BYTES {
        return;
    }
    for node in nodes {
        if out.len() >= MAX_EXPANDED_SNIPPET_BYTES {
            break;
        }
        match node {
            SnippetNode::Text(s) => push_str_bounded(out, s),
            SnippetNode::Tabstop(_) => {}
            SnippetNode::Placeholder { children, .. } => {
                render_preview(children, ctx, depth + 1, out);
            }
            SnippetNode::Choice { options, .. } => {
                if let Some(first) = options.first() {
                    push_str_bounded(out, first);
                }
            }
            SnippetNode::Variable { name, default } => {
                if let Some(val) = ctx.resolve_var(name) {
                    push_str_bounded(out, &val);
                } else if let Some(fallback) = default {
                    render_preview(fallback, ctx, depth + 1, out);
                }
            }
        }
    }
}

fn render_nodes(
    nodes: &[SnippetNode],
    ctx: &SnippetContext,
    mirrors: &BTreeMap<u32, String>,
    depth: usize,
    out: &mut String,
    tabstops: &mut Vec<TabstopSpan>,
) {
    if depth > MAX_SNIPPET_DEPTH || out.len() >= MAX_EXPANDED_SNIPPET_BYTES {
        return;
    }
    for node in nodes {
        if out.len() >= MAX_EXPANDED_SNIPPET_BYTES {
            break;
        }
        match node {
            SnippetNode::Text(s) => push_str_bounded(out, s),
            SnippetNode::Tabstop(index) => {
                let start = out.len();
                if *index != 0
                    && let Some(mirrored) = mirrors.get(index)
                {
                    push_str_bounded(out, mirrored);
                }
                let end = out.len();
                tabstops.push(TabstopSpan {
                    index: *index,
                    start,
                    end,
                    choices: Vec::new(),
                });
            }
            SnippetNode::Placeholder { index, children } => {
                let start = out.len();
                render_nodes(children, ctx, mirrors, depth + 1, out, tabstops);
                let end = out.len();
                tabstops.push(TabstopSpan {
                    index: *index,
                    start,
                    end,
                    choices: Vec::new(),
                });
            }
            SnippetNode::Choice { index, options } => {
                let start = out.len();
                if let Some(first) = options.first() {
                    push_str_bounded(out, first);
                }
                let end = out.len();
                tabstops.push(TabstopSpan {
                    index: *index,
                    start,
                    end,
                    choices: options.clone(),
                });
            }
            SnippetNode::Variable { name, default } => {
                if let Some(val) = ctx.resolve_var(name) {
                    push_str_bounded(out, &val);
                } else if let Some(fallback) = default {
                    render_nodes(fallback, ctx, mirrors, depth + 1, out, tabstops);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_nested_placeholders_choices_variables_and_escapes() {
        let mut ctx = SnippetContext::new();
        ctx.tm_filename = Some("handler.rs".to_owned());
        ctx.tm_line_number = 42;
        ctx.current_year = Some("2026".to_owned());
        ctx.clipboard = Some("copied_val".to_owned());

        let tpl = "// $TM_FILENAME ($TM_FILENAME_BASE) line $TM_LINE_NUMBER @ $CURRENT_YEAR\n\
                   pub ${1|fn,async fn,const fn|} ${2:handle_${3:event}}() {\n\
                       let cost = \\$100; // $CLIPBOARD \\}\n\
                       $0\n\
                   }";

        let expanded = expand_snippet(tpl, &ctx);
        assert_eq!(
            expanded.text,
            "// handler.rs (handler) line 42 @ 2026\n\
             pub fn handle_event() {\n\
                 let cost = $100; // copied_val }\n\
                 \n\
             }"
        );

        assert_eq!(expanded.tabstops.len(), 4);
        assert_eq!(expanded.tabstops[0].index, 1);
        assert_eq!(
            &expanded.text[expanded.tabstops[0].start..expanded.tabstops[0].end],
            "fn"
        );
        assert_eq!(
            expanded.tabstops[0].choices,
            vec!["fn", "async fn", "const fn"]
        );

        assert_eq!(expanded.tabstops[1].index, 2);
        assert_eq!(
            &expanded.text[expanded.tabstops[1].start..expanded.tabstops[1].end],
            "handle_event"
        );

        assert_eq!(expanded.tabstops[2].index, 3);
        assert_eq!(
            &expanded.text[expanded.tabstops[2].start..expanded.tabstops[2].end],
            "event"
        );

        assert_eq!(expanded.tabstops[3].index, 0);
        assert_eq!(expanded.tabstops[3].start, expanded.tabstops[3].end);
    }

    #[test]
    fn mirrors_placeholder_defaults_across_repeated_tabstops() {
        let expanded = expand_snippet(
            "struct ${1:Widget} {}\nimpl $1 { fn new() -> Self { $0Self {} } }",
            &SnippetContext::new(),
        );
        assert_eq!(
            expanded.text,
            "struct Widget {}\nimpl Widget { fn new() -> Self { Self {} } }"
        );
        let stops_for_1: Vec<&str> = expanded
            .tabstops
            .iter()
            .filter(|s| s.index == 1)
            .map(|s| &expanded.text[s.start..s.end])
            .collect();
        assert_eq!(stops_for_1, vec!["Widget", "Widget"]);
    }

    #[test]
    fn parses_vscode_snippets_jsonc_file() {
        let jsonc = r##"{
            // Rust test snippet
            "Unit Test": {
                "prefix": ["test", "utest"],
                "body": [
                    "#[test]",
                    "fn ${1:it_works}() {",
                    "    $0",
                    "}",
                ],
                "description": "Insert a Rust unit test",
                "scope": "rust",
            },
        }"##;

        let defs = parse_vscode_snippets_json(jsonc).unwrap();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name, "Unit Test");
        assert_eq!(defs[0].prefixes, vec!["test", "utest"]);
        assert_eq!(defs[0].scope.as_deref(), Some("rust"));
        assert!(defs[0].body.contains("#[test]\nfn ${1:it_works}()"));
    }

    #[test]
    fn bounds_deep_snippet_nesting_and_mirrored_output_growth() {
        let deep = format!("{}x{}", "${1:".repeat(120), "}".repeat(120));
        let expanded_deep = expand_snippet(&deep, &SnippetContext::new());
        assert!(expanded_deep.text.len() <= MAX_EXPANDED_SNIPPET_BYTES);

        let huge_mirror = format!("${{1:{}}}{}", "A".repeat(4096), "$1".repeat(200));
        let expanded_huge = expand_snippet(&huge_mirror, &SnippetContext::new());
        assert!(expanded_huge.text.len() <= MAX_EXPANDED_SNIPPET_BYTES);
    }

    #[test]
    fn snippet_session_navigates_tabstops_and_synthesizes_final_zero() {
        let expanded = expand_snippet("frac(${1:num}, ${2:den})", &SnippetContext::new());
        assert_eq!(expanded.text, "frac(num, den)");

        let mut session = SnippetSession::from_expanded(10, &expanded);
        assert_eq!(session.origin_byte, 10);
        assert!(session.is_active());
        assert_eq!(session.stops.len(), 3);
        assert_eq!(session.active_stop().map(|s| s.index), Some(1));
        assert_eq!(session.primary_range(), Some((15, 18)));
        assert!(session.contains_cursor(16));
        assert!(!session.contains_cursor(20));
        assert_eq!(session.prev_tabstop(), None);

        assert_eq!(session.next_tabstop(), Some((20, 23)));
        assert_eq!(session.active_stop().map(|s| s.index), Some(2));
        assert!(session.is_active());

        // Shift+Tab back to $1 and forward again to $2.
        assert_eq!(session.prev_tabstop(), Some((15, 18)));
        assert_eq!(session.next_tabstop(), Some((20, 23)));

        // Advance to synthesized $0 at origin + text.len() = 24; session finishes.
        assert_eq!(session.next_tabstop(), Some((24, 24)));
        assert_eq!(session.active_stop().map(|s| s.index), Some(0));
        assert!(!session.is_active());
        assert_eq!(session.next_tabstop(), None);
        assert_eq!(session.active_stop(), None);
    }

    #[test]
    fn snippet_session_handles_zero_only_and_cancel() {
        let expanded = expand_snippet("alpha ", &SnippetContext::new());
        let session = SnippetSession::from_expanded(4, &expanded);
        assert_eq!(session.primary_range(), Some((10, 10)));
        assert!(!session.is_active());

        let with_choices = expand_snippet("${1|ieee,apa|}: ${2:key}$0", &SnippetContext::new());
        let mut active = SnippetSession::from_expanded(0, &with_choices);
        assert!(active.is_active());
        assert_eq!(
            active.active_stop().map(|s| s.choices.as_slice()),
            Some(&["ieee".to_owned(), "apa".to_owned()][..])
        );
        active.cancel();
        assert!(!active.is_active());
        assert_eq!(active.primary_range(), None);
        assert_eq!(active.next_tabstop(), None);
        assert_eq!(active.prev_tabstop(), None);
    }

    #[test]
    fn snippet_session_tracks_buffer_edits_and_mirrors() {
        let prefix = "// ";
        let expanded = expand_snippet(
            "struct ${1:Widget} {}\nimpl $1 { fn id(&self) -> ${2:usize} { $0 } }",
            &SnippetContext::new(),
        );
        let mut buffer = format!("{prefix}{}", expanded.text);
        let mut session = SnippetSession::from_expanded(prefix.len(), &expanded);

        // Primary $1 and mirrored $1 both hold "Widget".
        let stop1 = session.active_stop().unwrap();
        assert_eq!(stop1.index, 1);
        assert_eq!(stop1.ranges.len(), 2);
        assert_eq!(&buffer[stop1.ranges[0].0..stop1.ranges[0].1], "Widget");
        assert_eq!(&buffer[stop1.ranges[1].0..stop1.ranges[1].1], "Widget");

        // Replace primary "Widget" with "ButtonPane" (len 6 -> 10).
        let (p_start, p_end) = session.primary_range().unwrap();
        let replacement = "ButtonPane";
        buffer.replace_range(p_start..p_end, replacement);
        let mirror_ranges = session.apply_buffer_edit(p_start, p_end - p_start, replacement.len());
        assert_eq!(mirror_ranges.len(), 1);

        // Sync mirrors into buffer and verify ranges match exact slices.
        let mirror_edits = session.sync_active_mirrors(replacement);
        assert_eq!(mirror_edits.len(), 1);
        for (s, e, text) in mirror_edits {
            buffer.replace_range(s..e, &text);
        }
        assert!(buffer.starts_with("// struct ButtonPane {}\nimpl ButtonPane "));

        let stop1_after = session.active_stop().unwrap();
        assert_eq!(
            &buffer[stop1_after.ranges[0].0..stop1_after.ranges[0].1],
            "ButtonPane"
        );
        assert_eq!(
            &buffer[stop1_after.ranges[1].0..stop1_after.ranges[1].1],
            "ButtonPane"
        );

        // Tab to $2 and verify it still slices "usize".
        let (s2, e2) = session.next_tabstop().unwrap();
        assert_eq!(&buffer[s2..e2], "usize");

        // Insert text before origin_byte and verify all ranges shift cleanly.
        buffer.insert_str(0, "/* hdr */ ");
        let _ = session.apply_buffer_edit(0, 0, 10);
        let (s2_shifted, e2_shifted) = session.primary_range().unwrap();
        assert_eq!(&buffer[s2_shifted..e2_shifted], "usize");
    }

    #[test]
    fn snippet_session_expands_adjacent_empty_tabstops_cleanly() {
        let expanded = expand_snippet("\\$${1}\\$${0}", &SnippetContext::new());
        assert_eq!(expanded.text, "$$");
        let mut session = SnippetSession::from_expanded(5, &expanded);
        assert_eq!(session.primary_range(), Some((6, 6)));

        // Typing "x+1" inside empty $1 expands $1 to (6, 9) and shifts $0 to (10, 10).
        let _ = session.apply_buffer_edit(6, 0, 3);
        assert_eq!(session.primary_range(), Some((6, 9)));
        assert_eq!(session.next_tabstop(), Some((10, 10)));
        assert!(!session.is_active());
    }
}
