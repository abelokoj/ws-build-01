//! Three-way merge conflict parser and resolver.
//!
//! Supports both standard Git `merge` markers (`<<<<<<<` / `=======` / `>>>>>>>`) and
//! `diff3` / `zdiff3` markers including the common ancestor section (`|||||||`).

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// Conflict marker format detected in a merge conflict block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConflictStyle {
    /// Two-way marker format (`<<<<<<<`, `=======`, `>>>>>>>`).
    Merge,
    /// Three-way marker format including the ancestor base section (`|||||||`).
    Diff3,
}

/// Resolution strategy chosen by the user for a single merge conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConflictChoice {
    /// Keep only the current (`HEAD` / ours) section.
    Current,
    /// Keep only the incoming (theirs) section.
    Incoming,
    /// Keep both sections with current placed before incoming.
    BothCurrentFirst,
    /// Keep both sections with incoming placed before current.
    BothIncomingFirst,
}

/// A parsed merge conflict region within a text buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictBlock {
    /// 0-based sequential index of this conflict within the document.
    pub index: usize,
    /// Whether an ancestor base section (`|||||||`) was present.
    pub style: ConflictStyle,
    /// 0-based line index of the opening `<<<<<<<` marker.
    pub start_line: usize,
    /// 0-based inclusive line index of the closing `>>>>>>>` marker.
    pub end_line: usize,
    /// Exact byte span from the start of the `<<<<<<<` line through the end of the `>>>>>>>` line.
    pub byte_range: Range<usize>,
    /// Label following `<<<<<<<` (for example `"HEAD"`).
    pub current_label: String,
    /// Optional label following `|||||||` in `diff3`/`zdiff3` conflicts.
    pub base_label: Option<String>,
    /// Label following `>>>>>>>` (for example `"feature/auth"`).
    pub incoming_label: String,
    /// Exact text of the current (`ours`) side, preserving line endings.
    pub current_text: String,
    /// Exact text of the ancestor (`base`) side when [`ConflictStyle::Diff3`] is detected.
    pub base_text: Option<String>,
    /// Exact text of the incoming (`theirs`) side, preserving line endings.
    pub incoming_text: String,
}

/// Parses all well-formed `merge` and `diff3`/`zdiff3` conflict blocks in `text`.
#[must_use]
pub fn parse_conflicts(text: &str) -> Vec<ConflictBlock> {
    let lines = line_spans(text);
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let Some((marker_len, current_label)) = parse_marker_line(lines[i].content, b'<') else {
            i += 1;
            continue;
        };

        let start_line = i;
        let start_byte = lines[i].start;
        let mut cursor = i + 1;

        let mut base_marker_line: Option<(usize, String)> = None;
        let mut sep_line: Option<usize> = None;
        let mut end_marker_line: Option<(usize, String)> = None;

        while cursor < lines.len() {
            let content = lines[cursor].content;
            if sep_line.is_none()
                && base_marker_line.is_none()
                && let Some((len, label)) = parse_marker_line(content, b'|')
                && len == marker_len
            {
                base_marker_line = Some((cursor, label));
                cursor += 1;
                continue;
            }
            if sep_line.is_none() && is_separator_line(content, marker_len) {
                sep_line = Some(cursor);
                cursor += 1;
                continue;
            }
            if sep_line.is_some()
                && let Some((len, label)) = parse_marker_line(content, b'>')
                && len == marker_len
            {
                end_marker_line = Some((cursor, label));
                break;
            }
            // Abort malformed nested start marker so we can resync at it.
            if parse_marker_line(content, b'<').is_some() {
                break;
            }
            cursor += 1;
        }

        let (Some(sep_idx), Some((end_idx, incoming_label))) = (sep_line, end_marker_line) else {
            i += 1;
            continue;
        };

        let current_start_byte = lines[start_line].end;
        let (style, current_end_byte, base_label, base_text) =
            if let Some((base_idx, label)) = base_marker_line {
                let base_start_byte = lines[base_idx].end;
                let base_end_byte = lines[sep_idx].start;
                (
                    ConflictStyle::Diff3,
                    lines[base_idx].start,
                    Some(label),
                    Some(text[base_start_byte..base_end_byte].to_owned()),
                )
            } else {
                (ConflictStyle::Merge, lines[sep_idx].start, None, None)
            };

        let incoming_start_byte = lines[sep_idx].end;
        let incoming_end_byte = lines[end_idx].start;
        let end_byte = lines[end_idx].end;

        blocks.push(ConflictBlock {
            index: blocks.len(),
            style,
            start_line,
            end_line: end_idx,
            byte_range: start_byte..end_byte,
            current_label,
            base_label,
            incoming_label,
            current_text: text[current_start_byte..current_end_byte].to_owned(),
            base_text,
            incoming_text: text[incoming_start_byte..incoming_end_byte].to_owned(),
        });

        i = end_idx + 1;
    }

    blocks
}

/// Resolves the `idx`-th conflict block in `text` according to `choice`.
///
/// Returns `None` if `idx` does not refer to a parsed conflict block.
#[must_use]
pub fn resolve_conflict(text: &str, idx: usize, choice: ConflictChoice) -> Option<String> {
    let conflicts = parse_conflicts(text);
    let block = conflicts.get(idx)?;
    let replacement = choose_replacement(block, choice);

    let mut resolved = String::with_capacity(text.len());
    resolved.push_str(&text[..block.byte_range.start]);
    resolved.push_str(&replacement);
    resolved.push_str(&text[block.byte_range.end..]);
    Some(resolved)
}

/// Resolves every conflict block in `text` using the same [`ConflictChoice`].
#[must_use]
pub fn resolve_all_conflicts(text: &str, choice: ConflictChoice) -> String {
    let conflicts = parse_conflicts(text);
    if conflicts.is_empty() {
        return text.to_owned();
    }

    let mut out = String::with_capacity(text.len());
    let mut last_end = 0;
    for block in &conflicts {
        out.push_str(&text[last_end..block.byte_range.start]);
        out.push_str(&choose_replacement(block, choice));
        last_end = block.byte_range.end;
    }
    out.push_str(&text[last_end..]);
    out
}

fn choose_replacement(block: &ConflictBlock, choice: ConflictChoice) -> String {
    match choice {
        ConflictChoice::Current => block.current_text.clone(),
        ConflictChoice::Incoming => block.incoming_text.clone(),
        ConflictChoice::BothCurrentFirst => {
            let mut combined =
                String::with_capacity(block.current_text.len() + block.incoming_text.len());
            combined.push_str(&block.current_text);
            combined.push_str(&block.incoming_text);
            combined
        }
        ConflictChoice::BothIncomingFirst => {
            let mut combined =
                String::with_capacity(block.current_text.len() + block.incoming_text.len());
            combined.push_str(&block.incoming_text);
            combined.push_str(&block.current_text);
            combined
        }
    }
}

struct LineSpan<'a> {
    start: usize,
    end: usize,
    content: &'a str,
}

fn line_spans(text: &str) -> Vec<LineSpan<'_>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            let end = idx + 1;
            let raw = &text[start..end];
            let content = raw.trim_end_matches(['\r', '\n']);
            spans.push(LineSpan {
                start,
                end,
                content,
            });
            start = end;
        }
    }
    if start < text.len() {
        let raw = &text[start..];
        let content = raw.trim_end_matches(['\r', '\n']);
        spans.push(LineSpan {
            start,
            end: text.len(),
            content,
        });
    }
    spans
}

fn parse_marker_line(line: &str, ch: u8) -> Option<(usize, String)> {
    let bytes = line.as_bytes();
    let count = bytes.iter().take_while(|&&b| b == ch).count();
    if count < 7 {
        return None;
    }
    let rest = &line[count..];
    if rest.is_empty() {
        Some((count, String::new()))
    } else if rest.starts_with(' ') || rest.starts_with('\t') {
        Some((count, rest.trim().to_owned()))
    } else {
        None
    }
}

fn is_separator_line(line: &str, expected_len: usize) -> bool {
    let bytes = line.as_bytes();
    let count = bytes.iter().take_while(|&&b| b == b'=').count();
    count == expected_len && line[count..].trim().is_empty()
}
