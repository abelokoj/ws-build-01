//! Vim Ex command parser and live-preview substitution engine (`inccommand=split`).
//!
//! Supports full Vim line ranges (`.`, `$`, `%`, `'<,'>`, `N,M`, relative offsets), core file
//! and split commands (`:w`, `:q`, `:wq`, `:x`, `:bd`, `:sp`, `:vsp`), regex substitution
//! (`:s/pat/rep/[gci]`, `:%s/...`) with structured [`PreviewHunk`] output, global commands
//! (`:g`, `:v`), `:sort [i][r][u][n]`, `:noh`, `:set`, `:earlier`, `:later`, `:checkhealth`,
//! and `:toolchains`.

use std::ops::Range;

use regex::{Captures, RegexBuilder, Replacer};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned when parsing or executing an Ex command.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ExError {
    /// Input command string was empty or contained only `:`.
    #[error("empty ex command")]
    EmptyCommand,
    /// Unrecognized command verb.
    #[error("unknown ex command: {0}")]
    UnknownCommand(String),
    /// Malformed or inverted line range.
    #[error("invalid line range: {0}")]
    InvalidRange(String),
    /// Malformed `:s` / `:g` / `:v` delimiter syntax.
    #[error("invalid substitute or global syntax: {0}")]
    InvalidSubstitute(String),
    /// Regex failed to compile.
    #[error("invalid regular expression: {0}")]
    InvalidRegex(String),
    /// Invalid flag or argument passed to a command.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
}

/// A single Ex line address specifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineAddress {
    /// Current cursor line (`.`).
    Current,
    /// Last line of the buffer (`$`).
    Last,
    /// 1-based explicit line number (`N`).
    Number(usize),
    /// Mark line reference (`'a`, `'<`, `'>`).
    Mark(char),
    /// Relative offset from a base address (e.g. `.+2`, `$-1`).
    Offset {
        /// Base line address.
        base: Box<LineAddress>,
        /// Signed line delta applied to `base`.
        delta: isize,
    },
}

/// Line range prefix parsed before an Ex command verb.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExRange {
    /// No explicit range supplied (command defaults apply).
    #[default]
    Default,
    /// Entire buffer (`%`, equivalent to `1,$`).
    EntireFile,
    /// Active or last visual selection (`'<,'>`).
    VisualSelection,
    /// Single addressed line.
    Single(LineAddress),
    /// Explicit start and end line addresses (`start,end`).
    Span {
        /// Start line address.
        start: LineAddress,
        /// End line address.
        end: LineAddress,
    },
}

impl ExRange {
    /// Resolves this [`ExRange`] into a 0-based half-open line range `start..end` within `total_lines`.
    ///
    /// `current_line` and `visual_lines` are 0-based indices (`visual_lines` is inclusive `(start, end)`).
    ///
    /// # Errors
    /// Returns [`ExError::InvalidRange`] if visual selection is referenced without active bounds
    /// or if a mark cannot be resolved.
    pub fn resolve_lines(
        &self,
        total_lines: usize,
        current_line: usize,
        visual_lines: Option<(usize, usize)>,
    ) -> Result<Range<usize>, ExError> {
        if total_lines == 0 {
            return Ok(0..0);
        }
        let max_idx = total_lines - 1;
        let cur = current_line.min(max_idx);

        match self {
            Self::Default => Ok(cur..(cur + 1)),
            Self::EntireFile => Ok(0..total_lines),
            Self::VisualSelection => {
                let (s, e) = visual_lines
                    .ok_or_else(|| ExError::InvalidRange("no visual selection".to_owned()))?;
                let lo = s.min(e).min(max_idx);
                let hi = s.max(e).min(max_idx);
                Ok(lo..(hi + 1))
            }
            Self::Single(addr) => {
                let idx = resolve_addr(addr, total_lines, cur, visual_lines)?;
                Ok(idx..(idx + 1))
            }
            Self::Span { start, end } => {
                let s = resolve_addr(start, total_lines, cur, visual_lines)?;
                let e = resolve_addr(end, total_lines, cur, visual_lines)?;
                let lo = s.min(e);
                let hi = s.max(e);
                Ok(lo..(hi + 1))
            }
        }
    }
}

/// Flags controlling `:s/pat/rep/[gci]` execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SubstituteFlags {
    /// Replace all occurrences on each line (`g`).
    pub global: bool,
    /// Prompt for confirmation before each replacement (`c`).
    pub confirm: bool,
    /// Case-insensitive pattern matching (`i`).
    pub ignore_case: bool,
}

/// Options parsed for `:sort [i][r][u][n]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SortOptions {
    /// Ignore ASCII/Unicode case when sorting (`i`).
    pub ignore_case: bool,
    /// Reverse sort order (`r` or `:sort!`).
    pub reverse: bool,
    /// Remove duplicate lines after sorting (`u`).
    pub unique: bool,
    /// Sort by the first signed integer found on each line (`n`).
    pub numeric: bool,
}

/// Parsed Ex command verb and payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExCommandKind {
    /// Write buffer (`:w`, `:write`).
    Write {
        /// Optional destination path.
        path: Option<String>,
        /// Force overwrite (`!`).
        force: bool,
    },
    /// Quit window (`:q`, `:quit`).
    Quit {
        /// Discard unsaved changes (`!`).
        force: bool,
    },
    /// Write and quit (`:wq`, `:x`, `:xit`).
    WriteQuit {
        /// Optional destination path.
        path: Option<String>,
        /// Force write/quit (`!`).
        force: bool,
    },
    /// Delete current buffer (`:bd`, `:bdelete`).
    BufferDelete {
        /// Force delete even if modified (`!`).
        force: bool,
    },
    /// Horizontal split (`:sp`, `:split`).
    Split {
        /// Optional file path to open in the new split.
        path: Option<String>,
    },
    /// Vertical split (`:vsp`, `:vsplit`).
    VSplit {
        /// Optional file path to open in the new split.
        path: Option<String>,
    },
    /// Regular expression substitution (`:s/pat/rep/[gci]`).
    Substitute {
        /// Regex pattern.
        pattern: String,
        /// Replacement template.
        replacement: String,
        /// Execution flags (`g`, `c`, `i`).
        flags: SubstituteFlags,
    },
    /// Global command across matching lines (`:g/pat/cmd`) or non-matching lines (`:v/pat/cmd`).
    Global {
        /// Regex pattern to test each line against.
        pattern: String,
        /// Ex command executed on each matched line.
        command: String,
        /// `true` for `:v` / `:g!` (non-matching lines).
        invert: bool,
    },
    /// Sort lines in range (`:sort [i][r][u][n]`).
    Sort(SortOptions),
    /// Clear active search highlighting (`:noh`, `:nohlsearch`).
    NoHighlight,
    /// Set or query an editor option (`:set key=val`).
    Set {
        /// Option name.
        option: String,
        /// Optional assigned value (`None` for boolean toggle/query).
        value: Option<String>,
    },
    /// Step backward along undo-tree timeline (`:earlier <spec>`).
    Earlier(String),
    /// Step forward along undo-tree timeline (`:later <spec>`).
    Later(String),
    /// Run built-in diagnostics check (`:checkhealth`).
    CheckHealth,
    /// Open the native managed toolchains / LSP installer (`:toolchains`).
    Toolchains,
    /// Jump directly to a single resolved line address (`:<N>`, `:$`, `:.+5`, `:'a`, etc.).
    GotoLine(LineAddress),
}

/// Complete parsed Ex command including its range prefix and verb.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExCommand {
    /// Line range over which the command operates.
    pub range: ExRange,
    /// Parsed command action and arguments.
    pub kind: ExCommandKind,
}

/// A single line diff preview emitted for `inccommand=split` live substitution previews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewHunk {
    /// 0-based line number in the buffer.
    pub line_index: usize,
    /// Original line content (without trailing line ending).
    pub before: String,
    /// Resulting line content after substitution (without trailing line ending).
    pub after: String,
    /// Number of regex matches substituted on this line.
    pub match_count: usize,
}

/// Result of executing [`execute_substitute`], including live preview hunks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubstituteResult {
    /// Full transformed document text preserving original line endings.
    pub output: String,
    /// Total number of pattern matches replaced across all affected lines.
    pub total_replacements: usize,
    /// Number of lines containing at least one match.
    pub lines_changed: usize,
    /// Per-line preview hunks suitable for an `inccommand=split` preview pane.
    pub preview_hunks: Vec<PreviewHunk>,
}

/// Parses a Vim Ex command line (with or without a leading `:`) into an [`ExCommand`].
///
/// # Errors
/// Returns [`ExError`] on empty input, malformed ranges, invalid `:s`/`:g`/`:v` syntax,
/// invalid `:sort` flags, or unknown commands.
pub fn parse_ex_command(input: &str) -> Result<ExCommand, ExError> {
    let trimmed = input.trim().trim_start_matches(':').trim();
    if trimmed.is_empty() {
        return Err(ExError::EmptyCommand);
    }

    let (range, rest) = parse_range_prefix(trimmed)?;
    let rest = rest.trim_start();

    // Bare single line address (e.g. `:42`, `:$`, `:.+5`, `:'a`).
    if rest.is_empty() {
        if let ExRange::Single(ref addr) = range {
            let target = addr.clone();
            return Ok(ExCommand {
                range,
                kind: ExCommandKind::GotoLine(target),
            });
        }
        return Err(ExError::EmptyCommand);
    }

    // Parse command verb (alphabetic characters).
    let verb_end = rest
        .char_indices()
        .find(|&(_, ch)| !ch.is_ascii_alphabetic())
        .map_or(rest.len(), |(idx, _)| idx);
    let verb = &rest[..verb_end];
    let after_verb = &rest[verb_end..];

    if verb.is_empty() {
        return Err(ExError::UnknownCommand(rest.to_owned()));
    }

    // Handle `:s` / `:substitute` immediately because delimiter may directly follow verb.
    if matches!(verb, "s" | "su" | "sub" | "substitute") {
        let (pattern, replacement, flags) = parse_substitute_args(after_verb)?;
        return Ok(ExCommand {
            range,
            kind: ExCommandKind::Substitute {
                pattern,
                replacement,
                flags,
            },
        });
    }

    // Handle `:g` / `:global` and `:v` / `:vglobal`.
    if matches!(verb, "g" | "gl" | "glo" | "global" | "v" | "vg" | "vglobal") {
        let mut invert = verb.starts_with('v');
        let mut args = after_verb;
        if let Some(stripped) = args.strip_prefix('!') {
            invert = !invert;
            args = stripped;
        }
        let (pattern, command) = parse_global_args(args)?;
        return Ok(ExCommand {
            range,
            kind: ExCommandKind::Global {
                pattern,
                command,
                invert,
            },
        });
    }

    let (force, arg_str) = match after_verb.strip_prefix('!') {
        Some(stripped) => (true, stripped.trim()),
        None => (false, after_verb.trim()),
    };

    let kind = match verb {
        "w" | "wr" | "write" => ExCommandKind::Write {
            path: non_empty_opt(arg_str),
            force,
        },
        "q" | "qu" | "qui" | "quit" => ExCommandKind::Quit { force },
        "wq" | "x" | "xi" | "xit" => ExCommandKind::WriteQuit {
            path: non_empty_opt(arg_str),
            force,
        },
        "bd" | "bdel" | "bdelete" => ExCommandKind::BufferDelete { force },
        "sp" | "spl" | "split" => ExCommandKind::Split {
            path: non_empty_opt(arg_str),
        },
        "vsp" | "vspl" | "vsplit" => ExCommandKind::VSplit {
            path: non_empty_opt(arg_str),
        },
        "sort" | "sor" => {
            let mut opts = parse_sort_options(arg_str)?;
            if force {
                opts.reverse = true;
            }
            ExCommandKind::Sort(opts)
        }
        "noh" | "nohl" | "nohlsearch" => ExCommandKind::NoHighlight,
        "set" | "se" => parse_set_args(arg_str)?,
        "earlier" | "ea" => {
            if arg_str.is_empty() {
                return Err(ExError::InvalidArgument(
                    ":earlier requires a step or duration (e.g. `1`, `5m`)".to_owned(),
                ));
            }
            ExCommandKind::Earlier(arg_str.to_owned())
        }
        "later" | "lat" => {
            if arg_str.is_empty() {
                return Err(ExError::InvalidArgument(
                    ":later requires a step or duration (e.g. `1`, `5m`)".to_owned(),
                ));
            }
            ExCommandKind::Later(arg_str.to_owned())
        }
        "checkhealth" | "che" => ExCommandKind::CheckHealth,
        "toolchains" | "Toolchains" => ExCommandKind::Toolchains,
        _ => return Err(ExError::UnknownCommand(verb.to_owned())),
    };

    Ok(ExCommand { range, kind })
}

struct CountingReplacer<'a> {
    replacement: &'a str,
    count: usize,
}

impl Replacer for CountingReplacer<'_> {
    fn replace_append(&mut self, caps: &Captures<'_>, dst: &mut String) {
        self.count += 1;
        caps.expand(self.replacement, dst);
    }
}

/// Executes a regex substitution over lines in `line_range` (0-based half-open) and returns
/// the resulting document alongside `inccommand=split` [`PreviewHunk`] entries.
///
/// # Errors
/// Returns [`ExError::InvalidRegex`] if `pattern` fails to compile.
pub fn execute_substitute(
    text: &str,
    line_range: Range<usize>,
    pattern: &str,
    replacement: &str,
    flags: SubstituteFlags,
) -> Result<SubstituteResult, ExError> {
    let re = RegexBuilder::new(pattern)
        .case_insensitive(flags.ignore_case)
        .build()
        .map_err(|err| ExError::InvalidRegex(err.to_string()))?;

    let mut output = String::with_capacity(text.len());
    let mut total_replacements = 0_usize;
    let mut lines_changed = 0_usize;
    let mut preview_hunks = Vec::new();

    for (line_idx, raw_line) in split_lines_preserving_endings(text).into_iter().enumerate() {
        let (content, ending) = split_ending(raw_line);
        if line_range.contains(&line_idx) {
            let mut replacer = CountingReplacer {
                replacement,
                count: 0,
            };
            let replaced = if flags.global {
                re.replace_all(content, replacer.by_ref())
            } else {
                re.replace(content, replacer.by_ref())
            };
            if replacer.count > 0 {
                output.push_str(&replaced);
                output.push_str(ending);
                total_replacements += replacer.count;
                lines_changed += 1;
                preview_hunks.push(PreviewHunk {
                    line_index: line_idx,
                    before: content.to_owned(),
                    after: replaced.into_owned(),
                    match_count: replacer.count,
                });
                continue;
            }
        }
        output.push_str(raw_line);
    }

    Ok(SubstituteResult {
        output,
        total_replacements,
        lines_changed,
        preview_hunks,
    })
}

/// Executes `:sort [i][r][u][n]` over `line_range` (0-based half-open), preserving line endings.
#[must_use]
pub fn execute_sort(text: &str, line_range: Range<usize>, opts: SortOptions) -> String {
    let raw_lines = split_lines_preserving_endings(text);
    if raw_lines.is_empty() {
        return String::new();
    }

    let start = line_range.start.min(raw_lines.len());
    let end = line_range.end.min(raw_lines.len());
    if start >= end {
        return text.to_owned();
    }

    let default_ending = raw_lines[start..end]
        .iter()
        .map(|l| split_ending(l).1)
        .find(|e| !e.is_empty())
        .unwrap_or("\n");
    let had_trailing_nl = !split_ending(raw_lines[end - 1]).1.is_empty();

    let mut target: Vec<String> = raw_lines[start..end]
        .iter()
        .map(|l| split_ending(l).0.to_owned())
        .collect();

    target.sort_by(|a, b| {
        let ord = if opts.numeric {
            let na = extract_first_number(a);
            let nb = extract_first_number(b);
            na.cmp(&nb)
                .then_with(|| compare_lines(a, b, opts.ignore_case))
        } else {
            compare_lines(a, b, opts.ignore_case)
        };
        if opts.reverse { ord.reverse() } else { ord }
    });

    if opts.unique {
        target.dedup_by(|a, b| {
            if opts.ignore_case {
                a.to_lowercase() == b.to_lowercase()
            } else {
                a == b
            }
        });
    }

    let mut out = String::with_capacity(text.len());
    for line in &raw_lines[..start] {
        out.push_str(line);
    }
    let last_target_idx = target.len().saturating_sub(1);
    for (idx, line) in target.iter().enumerate() {
        out.push_str(line);
        if idx < last_target_idx || had_trailing_nl || end < raw_lines.len() {
            out.push_str(default_ending);
        }
    }
    for line in &raw_lines[end..] {
        out.push_str(line);
    }
    out
}

fn compare_lines(a: &str, b: &str, ignore_case: bool) -> std::cmp::Ordering {
    if ignore_case {
        a.to_lowercase().cmp(&b.to_lowercase())
    } else {
        a.cmp(b)
    }
}

fn extract_first_number(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let is_signed_digit =
            bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
        if bytes[i].is_ascii_digit() || is_signed_digit {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            return s[start..i].parse::<i64>().ok();
        }
        i += 1;
    }
    None
}

fn split_lines_preserving_endings(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split_inclusive('\n').collect()
}

fn split_ending(line: &str) -> (&str, &str) {
    if let Some(stripped) = line.strip_suffix("\r\n") {
        (stripped, "\r\n")
    } else if let Some(stripped) = line.strip_suffix('\n') {
        (stripped, "\n")
    } else {
        (line, "")
    }
}

fn non_empty_opt(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

fn parse_range_prefix(input: &str) -> Result<(ExRange, &str), ExError> {
    if let Some(rest) = input.strip_prefix('%') {
        return Ok((ExRange::EntireFile, rest));
    }
    if let Some(rest) = input.strip_prefix("'<,'>") {
        return Ok((ExRange::VisualSelection, rest));
    }

    let Some((first, after_first)) = parse_line_address(input)? else {
        return Ok((ExRange::Default, input));
    };

    let after_ws = after_first.trim_start();
    if let Some(after_sep) = after_ws
        .strip_prefix(',')
        .or_else(|| after_ws.strip_prefix(';'))
    {
        let after_sep = after_sep.trim_start();
        let Some((second, rest)) = parse_line_address(after_sep)? else {
            return Err(ExError::InvalidRange(format!(
                "missing end address in `{input}`"
            )));
        };
        if first == LineAddress::Mark('<') && second == LineAddress::Mark('>') {
            return Ok((ExRange::VisualSelection, rest));
        }
        return Ok((
            ExRange::Span {
                start: first,
                end: second,
            },
            rest,
        ));
    }

    Ok((ExRange::Single(first), after_first))
}

fn parse_line_address(input: &str) -> Result<Option<(LineAddress, &str)>, ExError> {
    let s = input.trim_start();
    let (mut addr, mut rest) = if let Some(r) = s.strip_prefix('.') {
        (LineAddress::Current, r)
    } else if let Some(r) = s.strip_prefix('$') {
        (LineAddress::Last, r)
    } else if let Some(r) = s.strip_prefix('\'') {
        let Some(mark) = r.chars().next() else {
            return Err(ExError::InvalidRange(
                "incomplete mark address `'`".to_owned(),
            ));
        };
        (LineAddress::Mark(mark), &r[mark.len_utf8()..])
    } else if s.starts_with(|c: char| c.is_ascii_digit()) {
        let end = s
            .char_indices()
            .find(|&(_, c)| !c.is_ascii_digit())
            .map_or(s.len(), |(idx, _)| idx);
        let num = s[..end]
            .parse::<usize>()
            .map_err(|_| ExError::InvalidRange(s[..end].to_owned()))?;
        (LineAddress::Number(num), &s[end..])
    } else {
        return Ok(None);
    };

    // Parse optional chained `+N` / `-N` offsets.
    loop {
        let sign = if let Some(r) = rest.strip_prefix('+') {
            rest = r;
            1_isize
        } else if let Some(r) = rest.strip_prefix('-') {
            rest = r;
            -1_isize
        } else {
            break;
        };

        let digits_end = rest
            .char_indices()
            .find(|&(_, c)| !c.is_ascii_digit())
            .map_or(rest.len(), |(idx, _)| idx);
        let magnitude = if digits_end == 0 {
            1_isize
        } else {
            rest[..digits_end]
                .parse::<isize>()
                .map_err(|_| ExError::InvalidRange(rest[..digits_end].to_owned()))?
        };
        rest = &rest[digits_end..];
        addr = LineAddress::Offset {
            base: Box::new(addr),
            delta: sign * magnitude,
        };
    }

    Ok(Some((addr, rest)))
}

fn resolve_addr(
    addr: &LineAddress,
    total_lines: usize,
    current_line: usize,
    visual_lines: Option<(usize, usize)>,
) -> Result<usize, ExError> {
    let max_idx = total_lines.saturating_sub(1);
    match addr {
        LineAddress::Current => Ok(current_line.min(max_idx)),
        LineAddress::Last => Ok(max_idx),
        LineAddress::Number(n) => Ok(n.saturating_sub(1).min(max_idx)),
        LineAddress::Mark('<') => visual_lines
            .map(|(s, e)| s.min(e).min(max_idx))
            .ok_or_else(|| ExError::InvalidRange("visual start mark `'<` not set".to_owned())),
        LineAddress::Mark('>') => visual_lines
            .map(|(s, e)| s.max(e).min(max_idx))
            .ok_or_else(|| ExError::InvalidRange("visual end mark `'>` not set".to_owned())),
        LineAddress::Mark(m) => Err(ExError::InvalidRange(format!("unresolved mark `'{m}`"))),
        LineAddress::Offset { base, delta } => {
            let b = resolve_addr(base, total_lines, current_line, visual_lines)?;
            let shifted = (b as isize).saturating_add(*delta);
            Ok(shifted.clamp(0, max_idx as isize) as usize)
        }
    }
}

fn parse_substitute_args(input: &str) -> Result<(String, String, SubstituteFlags), ExError> {
    let mut chars = input.chars();
    let Some(delim) = chars.next() else {
        return Err(ExError::InvalidSubstitute(
            "expected delimiter after `:s`".to_owned(),
        ));
    };
    if delim.is_ascii_alphanumeric() || delim.is_whitespace() || delim == '\\' {
        return Err(ExError::InvalidSubstitute(format!(
            "invalid substitute delimiter `{delim}`"
        )));
    }

    let rest = &input[delim.len_utf8()..];
    let (pattern, after_pat) = split_delimited_part(rest, delim);
    let Some(after_pat) = after_pat else {
        return Err(ExError::InvalidSubstitute(
            "missing replacement separator".to_owned(),
        ));
    };

    let (replacement, after_rep) = split_delimited_part(after_pat, delim);
    let mut flags = SubstituteFlags::default();
    if let Some(flag_str) = after_rep {
        for ch in flag_str.trim().chars() {
            match ch {
                'g' => flags.global = true,
                'c' => flags.confirm = true,
                'i' => flags.ignore_case = true,
                other => {
                    return Err(ExError::InvalidArgument(format!(
                        "unknown substitute flag `{other}`"
                    )));
                }
            }
        }
    }

    Ok((pattern, replacement, flags))
}

fn parse_global_args(input: &str) -> Result<(String, String), ExError> {
    let mut chars = input.chars();
    let Some(delim) = chars.next() else {
        return Err(ExError::InvalidSubstitute(
            "expected delimiter after `:g`/`:v`".to_owned(),
        ));
    };
    if delim.is_ascii_alphanumeric() || delim.is_whitespace() || delim == '\\' {
        return Err(ExError::InvalidSubstitute(format!(
            "invalid global delimiter `{delim}`"
        )));
    }
    let rest = &input[delim.len_utf8()..];
    let (pattern, after_pat) = split_delimited_part(rest, delim);
    let command = after_pat.unwrap_or("p").trim().to_owned();
    let command = if command.is_empty() {
        "p".to_owned()
    } else {
        command
    };
    Ok((pattern, command))
}

/// Splits `s` at the first unescaped `delim`, unescaping `\<delim>` in the returned segment.
fn split_delimited_part(s: &str, delim: char) -> (String, Option<&str>) {
    let mut out = String::new();
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            if ch != delim {
                out.push('\\');
            }
            out.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == delim {
            return (out, Some(&s[idx + ch.len_utf8()..]));
        }
        out.push(ch);
    }
    if escaped {
        out.push('\\');
    }
    (out, None)
}

fn parse_sort_options(args: &str) -> Result<SortOptions, ExError> {
    let mut opts = SortOptions::default();
    for ch in args.chars() {
        if ch.is_whitespace() {
            continue;
        }
        match ch {
            'i' => opts.ignore_case = true,
            'r' => opts.reverse = true,
            'u' => opts.unique = true,
            'n' => opts.numeric = true,
            other => {
                return Err(ExError::InvalidArgument(format!(
                    "unknown :sort flag `{other}`"
                )));
            }
        }
    }
    Ok(opts)
}

fn parse_set_args(args: &str) -> Result<ExCommandKind, ExError> {
    if args.is_empty() {
        return Err(ExError::InvalidArgument(
            ":set requires an option name".to_owned(),
        ));
    }
    if let Some((opt, val)) = args.split_once('=').or_else(|| args.split_once(':')) {
        let option = opt.trim();
        if option.is_empty() {
            return Err(ExError::InvalidArgument("empty option name".to_owned()));
        }
        Ok(ExCommandKind::Set {
            option: option.to_owned(),
            value: Some(val.trim().to_owned()),
        })
    } else {
        Ok(ExCommandKind::Set {
            option: args.to_owned(),
            value: None,
        })
    }
}
