//! Shell integration (OSC 133 / OSC 633 / OSC 7), OSC 8 hyperlinks,
//! terminal link detection, and Kitty Graphics Protocol APC header parsing.

use std::ops::RangeInclusive;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum number of completed [`CommandDecoration`] records retained
/// by [`ShellIntegrationState`].
pub const DEFAULT_MAX_DECORATIONS: usize = 10_000;

/// Parsed shell integration marker from an OSC 133, OSC 633, or OSC 7 sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandMark {
    /// Prompt start (`OSC 133;A` or `OSC 633;A`).
    PromptStart,
    /// Command input start after prompt (`OSC 133;B` or `OSC 633;B`).
    CommandStart,
    /// Command execution started (`OSC 133;C` or `OSC 633;C`).
    CommandExecuted,
    /// Command finished with an optional exit status (`OSC 133;D[;code]` or `OSC 633;D[;code]`).
    CommandFinished(Option<i32>),
    /// Explicit command line string (`OSC 633;E;<cmd>`).
    CommandLine(String),
    /// Key-value property reported by OSC 633 shell integration (`OSC 633;P;<key>=<value>`).
    Property {
        /// Property name (for example `"Cwd"`).
        key: String,
        /// Property value.
        value: String,
    },
    /// Current working directory reported via `OSC 7;file://host/path`.
    CurrentWorkingDirectory(String),
}

/// High-level lifecycle phase of the interactive shell prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShellPhase {
    /// No shell integration sequence has been observed yet, or the previous command finished.
    #[default]
    Idle,
    /// Shell is currently rendering its prompt (after `133;A`).
    Prompt,
    /// User is typing a command at the prompt (after `133;B`).
    Input,
    /// A command is actively executing and emitting output (after `133;C`).
    Executing,
}

/// Visual status derived from a [`CommandDecoration`], suitable for rendering
/// gutter status dots (green/red/running/neutral).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandStatus {
    /// Command has not yet emitted `133;D`.
    Running,
    /// Command exited with code `0`.
    Succeeded,
    /// Command exited with a non-zero exit code.
    Failed(i32),
    /// Command finished (`133;D`) without reporting an exit code.
    Unknown,
}

/// Recorded command boundary metadata for gutter decorations, command jumping
/// (`Ctrl+Up` / `Ctrl+Down`), and select-command-output actions.
///
/// All row coordinates are monotonic absolute row indices (including evicted
/// scrollback lines) as supplied by the terminal buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandDecoration {
    /// Absolute row where the prompt started (`133;A`).
    pub prompt_row: usize,
    /// Absolute row where command input started (`133;B`), if seen.
    pub command_row: Option<usize>,
    /// Absolute row where command output started (`133;C`), if seen.
    pub output_start_row: Option<usize>,
    /// Absolute row where command execution finished (`133;D`), if finished.
    pub end_row: Option<usize>,
    /// Reported exit status code from `133;D;<code>`, if any.
    pub exit_code: Option<i32>,
    /// Working directory active when the command was started or updated.
    pub cwd: Option<String>,
    /// Command text reported via `633;E;<cmd>`, if provided by the shell.
    pub command_line: Option<String>,
}

impl CommandDecoration {
    /// Returns the execution status for rendering gutter status indicators.
    #[must_use]
    pub const fn status(&self) -> CommandStatus {
        match (self.end_row, self.exit_code) {
            (None, _) => CommandStatus::Running,
            (Some(_), Some(0)) => CommandStatus::Succeeded,
            (Some(_), Some(code)) => CommandStatus::Failed(code),
            (Some(_), None) => CommandStatus::Unknown,
        }
    }

    /// Returns the inclusive absolute row range covering this command's output,
    /// if both start and end rows are known and non-inverted.
    ///
    /// Because shells typically emit `OSC 133;D` / `OSC 633;D` on the first row
    /// following the command's trailing newline (the next prompt row), `end_row`
    /// is treated as exclusive whenever `end_row > output_start_row`.
    #[must_use]
    pub const fn output_row_range(&self) -> Option<RangeInclusive<usize>> {
        match (self.output_start_row, self.end_row) {
            (Some(start), Some(end)) if start < end => Some(start..=(end - 1)),
            (Some(start), Some(end)) if start == end => Some(start..=end),
            _ => None,
        }
    }
}

/// Stateful OSC 133 / OSC 633 / OSC 7 shell integration tracker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellIntegrationState {
    phase: ShellPhase,
    cwd: Option<String>,
    active_command: Option<CommandDecoration>,
    decorations: Vec<CommandDecoration>,
    max_decorations: usize,
}

impl Default for ShellIntegrationState {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellIntegrationState {
    /// Creates a new shell integration tracker with [`DEFAULT_MAX_DECORATIONS`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_max_decorations(DEFAULT_MAX_DECORATIONS)
    }

    /// Creates a new shell integration tracker retaining at most `max_decorations`
    /// completed command records.
    #[must_use]
    pub fn with_max_decorations(max_decorations: usize) -> Self {
        Self {
            phase: ShellPhase::Idle,
            cwd: None,
            active_command: None,
            decorations: Vec::new(),
            max_decorations,
        }
    }

    /// Returns the current shell lifecycle phase.
    #[must_use]
    pub const fn phase(&self) -> ShellPhase {
        self.phase
    }

    /// Returns the latest live working directory reported via OSC 7 or OSC 633.
    #[must_use]
    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    /// Returns completed command decorations in chronological order.
    #[must_use]
    pub fn decorations(&self) -> &[CommandDecoration] {
        &self.decorations
    }

    /// Returns the currently in-progress command decoration, if any.
    #[must_use]
    pub const fn active_command(&self) -> Option<&CommandDecoration> {
        self.active_command.as_ref()
    }

    /// Resets tracked commands and phase while preserving capacity settings.
    pub fn clear(&mut self) {
        self.phase = ShellPhase::Idle;
        self.active_command = None;
        self.decorations.clear();
    }

    /// Prunes completed decorations whose `end_row` (or `prompt_row`) falls strictly
    /// before `min_absolute_row`.
    pub fn prune_before(&mut self, min_absolute_row: usize) {
        self.decorations
            .retain(|d| d.end_row.unwrap_or(d.prompt_row) >= min_absolute_row);
    }

    /// Parses an OSC parameter list into a [`CommandMark`] if it represents an
    /// OSC 133, OSC 633, or OSC 7 sequence.
    #[must_use]
    pub fn parse_osc(params: &[&[u8]]) -> Option<CommandMark> {
        let code = std::str::from_utf8(params.first()?).ok()?;
        match code {
            "133" | "633" => Self::parse_osc_133_633(code, &params[1..]),
            "7" => {
                if params.len() < 2 {
                    return None;
                }
                let mut parts = Vec::with_capacity(params.len() - 1);
                for seg in &params[1..] {
                    parts.push(std::str::from_utf8(seg).ok()?);
                }
                let uri = parts.join(";");
                parse_osc7_cwd(&uri).map(CommandMark::CurrentWorkingDirectory)
            }
            _ => None,
        }
    }

    fn parse_osc_133_633(code: &str, rest: &[&[u8]]) -> Option<CommandMark> {
        let marker = std::str::from_utf8(rest.first()?).ok()?;
        match marker {
            "A" => Some(CommandMark::PromptStart),
            "B" => Some(CommandMark::CommandStart),
            "C" => Some(CommandMark::CommandExecuted),
            "D" => {
                let exit_code = rest
                    .get(1)
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|s| s.trim().parse::<i32>().ok());
                Some(CommandMark::CommandFinished(exit_code))
            }
            "E" if code == "633" => {
                let cmd_bytes = rest.get(1).copied().unwrap_or_default();
                let cmd = std::str::from_utf8(cmd_bytes).ok()?;
                Some(CommandMark::CommandLine(unescape_osc633_value(cmd)))
            }
            "P" if code == "633" => {
                let kv_bytes = *rest.get(1)?;
                let kv = std::str::from_utf8(kv_bytes).ok()?;
                let (key, value) = kv.split_once('=')?;
                Some(CommandMark::Property {
                    key: key.to_string(),
                    value: unescape_osc633_value(value),
                })
            }
            _ => None,
        }
    }

    /// Parses and applies an OSC sequence at `absolute_row`, returning the parsed
    /// [`CommandMark`] if recognized.
    pub fn handle_osc(&mut self, params: &[&[u8]], absolute_row: usize) -> Option<CommandMark> {
        let mark = Self::parse_osc(params)?;
        self.apply_mark(&mark, absolute_row);
        Some(mark)
    }

    /// Applies a parsed [`CommandMark`] at `absolute_row`.
    pub fn apply_mark(&mut self, mark: &CommandMark, absolute_row: usize) {
        match mark {
            CommandMark::PromptStart => {
                // If an active command already executed without an explicit D mark,
                // finalize it before starting the next prompt.
                if let Some(mut prev) = self.active_command.take()
                    && prev.output_start_row.is_some()
                {
                    prev.end_row = Some(absolute_row.max(prev.prompt_row));
                    self.push_decoration(prev);
                }
                self.phase = ShellPhase::Prompt;
                self.active_command = Some(CommandDecoration {
                    prompt_row: absolute_row,
                    command_row: None,
                    output_start_row: None,
                    end_row: None,
                    exit_code: None,
                    cwd: self.cwd.clone(),
                    command_line: None,
                });
            }
            CommandMark::CommandStart => {
                self.phase = ShellPhase::Input;
                let cmd = self
                    .active_command
                    .get_or_insert_with(|| CommandDecoration {
                        prompt_row: absolute_row,
                        command_row: None,
                        output_start_row: None,
                        end_row: None,
                        exit_code: None,
                        cwd: self.cwd.clone(),
                        command_line: None,
                    });
                cmd.command_row = Some(absolute_row);
            }
            CommandMark::CommandExecuted => {
                self.phase = ShellPhase::Executing;
                let cmd = self
                    .active_command
                    .get_or_insert_with(|| CommandDecoration {
                        prompt_row: absolute_row,
                        command_row: Some(absolute_row),
                        output_start_row: None,
                        end_row: None,
                        exit_code: None,
                        cwd: self.cwd.clone(),
                        command_line: None,
                    });
                cmd.output_start_row = Some(absolute_row);
                if cmd.cwd.is_none() {
                    cmd.cwd = self.cwd.clone();
                }
            }
            CommandMark::CommandFinished(exit_code) => {
                self.phase = ShellPhase::Idle;
                let mut finished =
                    self.active_command
                        .take()
                        .unwrap_or_else(|| CommandDecoration {
                            prompt_row: absolute_row,
                            command_row: None,
                            output_start_row: None,
                            end_row: None,
                            exit_code: None,
                            cwd: self.cwd.clone(),
                            command_line: None,
                        });
                finished.end_row = Some(absolute_row);
                finished.exit_code = *exit_code;
                if finished.cwd.is_none() {
                    finished.cwd = self.cwd.clone();
                }
                self.push_decoration(finished);
            }
            CommandMark::CommandLine(line) => {
                if let Some(cmd) = self.active_command.as_mut() {
                    cmd.command_line = Some(line.clone());
                }
            }
            CommandMark::Property { key, value } => {
                if key.eq_ignore_ascii_case("cwd") {
                    self.cwd = Some(value.clone());
                    if let Some(cmd) = self.active_command.as_mut() {
                        cmd.cwd = Some(value.clone());
                    }
                }
            }
            CommandMark::CurrentWorkingDirectory(path) => {
                self.cwd = Some(path.clone());
                if let Some(cmd) = self.active_command.as_mut() {
                    cmd.cwd = Some(path.clone());
                }
            }
        }
    }

    fn push_decoration(&mut self, decoration: CommandDecoration) {
        if self.max_decorations == 0 {
            return;
        }
        if self.decorations.len() >= self.max_decorations {
            let excess = self.decorations.len() - self.max_decorations + 1;
            self.decorations.drain(..excess);
        }
        self.decorations.push(decoration);
    }

    /// Returns the prompt row of the nearest command strictly before `current_row`
    /// (supports `Ctrl+Up` jump-to-previous-command).
    #[must_use]
    pub fn previous_command_row(&self, current_row: usize) -> Option<usize> {
        let mut best: Option<usize> = None;
        for row in self.all_prompt_rows() {
            if row < current_row {
                best = Some(best.map_or(row, |prev| prev.max(row)));
            }
        }
        best
    }

    /// Returns the prompt row of the nearest command strictly after `current_row`
    /// (supports `Ctrl+Down` jump-to-next-command).
    #[must_use]
    pub fn next_command_row(&self, current_row: usize) -> Option<usize> {
        let mut best: Option<usize> = None;
        for row in self.all_prompt_rows() {
            if row > current_row {
                best = Some(best.map_or(row, |prev| prev.min(row)));
            }
        }
        best
    }

    /// Finds the command decoration covering `absolute_row`, if any.
    #[must_use]
    pub fn decoration_at_row(&self, absolute_row: usize) -> Option<&CommandDecoration> {
        if let Some(active) = self.active_command.as_ref()
            && absolute_row >= active.prompt_row
        {
            return Some(active);
        }
        self.decorations.iter().rev().find(|d| {
            let end = d.end_row.unwrap_or(d.prompt_row);
            absolute_row >= d.prompt_row && absolute_row <= end
        })
    }

    fn all_prompt_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.decorations
            .iter()
            .map(|d| d.prompt_row)
            .chain(self.active_command.iter().map(|d| d.prompt_row))
    }
}

/// Parses an OSC 7 `file://host/path` URI into a decoded local filesystem path.
///
/// Handles percent-encoded UTF-8 sequences (e.g. `%20`) and strips the leading
/// `/` from Windows drive paths such as `file://DESKTOP/C:/Projects/demo` -> `C:/Projects/demo`.
#[must_use]
pub fn parse_osc7_cwd(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let scheme = trimmed.get(..7)?;
    if !scheme.eq_ignore_ascii_case("file://") {
        return None;
    }
    let without_scheme = &trimmed[7..];

    // Strip the authority/host component up to the first '/'.
    let path_start = without_scheme.find('/')?;
    let raw_path = &without_scheme[path_start..];
    let decoded = percent_decode(raw_path);

    // Normalize `/C:/...` on Windows-style file URIs to `C:/...`.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        Some(decoded[1..].to_string())
    } else {
        Some(decoded)
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn unescape_osc633_value(input: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(input.len());
    let mut chars = input.chars();
    let mut utf8_buf = [0u8; 4];
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('x') => {
                    let h1 = chars.next();
                    let h2 = chars.next();
                    if let (Some(c1), Some(c2)) = (h1, h2)
                        && c1.is_ascii_hexdigit()
                        && c2.is_ascii_hexdigit()
                        && let (Some(hi), Some(lo)) = (hex_value(c1 as u8), hex_value(c2 as u8))
                    {
                        out.push((hi << 4) | lo);
                    } else {
                        out.extend_from_slice(b"\\x");
                        if let Some(c1) = h1 {
                            out.extend_from_slice(c1.encode_utf8(&mut utf8_buf).as_bytes());
                        }
                        if let Some(c2) = h2 {
                            out.extend_from_slice(c2.encode_utf8(&mut utf8_buf).as_bytes());
                        }
                    }
                }
                Some('\\') => out.push(b'\\'),
                Some(other) => {
                    out.push(b'\\');
                    out.extend_from_slice(other.encode_utf8(&mut utf8_buf).as_bytes());
                }
                None => out.push(b'\\'),
            }
        } else {
            out.extend_from_slice(c.encode_utf8(&mut utf8_buf).as_bytes());
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Hyperlink metadata parsed from an OSC 8 sequence (`\x1b]8;params;uri\x07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Osc8Hyperlink {
    /// Optional explicit link grouping identifier (`id=<value>`).
    pub id: Option<String>,
    /// Target URI of the hyperlink.
    pub uri: String,
}

/// Parses an OSC 8 hyperlink parameter slice.
///
/// - Returns `None` when `params` is not an OSC 8 sequence.
/// - Returns `Some(None)` when the sequence closes the active hyperlink (`8;;`).
/// - Returns `Some(Some(Osc8Hyperlink))` when the sequence opens a hyperlink.
#[must_use]
pub fn parse_osc8_hyperlink(params: &[&[u8]]) -> Option<Option<Osc8Hyperlink>> {
    let code = std::str::from_utf8(params.first()?).ok()?;
    if code != "8" {
        return None;
    }

    let param_str = params
        .get(1)
        .and_then(|b| std::str::from_utf8(b).ok())
        .unwrap_or_default();
    let uri = if params.len() >= 3 {
        let mut parts = Vec::with_capacity(params.len() - 2);
        for seg in &params[2..] {
            let Ok(s) = std::str::from_utf8(seg) else {
                return None;
            };
            parts.push(s);
        }
        parts.join(";")
    } else {
        String::new()
    };

    if uri.is_empty() {
        return Some(None);
    }

    let mut id = None;
    for pair in param_str.split(':') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "id"
            && !v.is_empty()
        {
            id = Some(v.to_string());
        }
    }

    Some(Some(Osc8Hyperlink { id, uri }))
}

/// Category of an auto-detected clickable terminal link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalLinkKind {
    /// Web or URI link (`https://...`, `http://...`, `file://...`, etc.).
    Url,
    /// Local source file path with optional line and column coordinates.
    FileLocation,
}

/// A clickable link detected inside a line of terminal output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalLink {
    /// Kind of detected link.
    pub kind: TerminalLinkKind,
    /// Inclusive UTF-8 byte start offset in the input line.
    pub start_byte: usize,
    /// Exclusive UTF-8 byte end offset in the input line.
    pub end_byte: usize,
    /// Inclusive 0-based character column start in the input line.
    pub start_col: usize,
    /// Exclusive 0-based character column end in the input line.
    pub end_col: usize,
    /// Exact matched text slice from the input line.
    pub raw: String,
    /// Normalized link target (URL string or file path without `:line:col`).
    pub target: String,
    /// Optional 1-based line number for [`TerminalLinkKind::FileLocation`].
    pub line: Option<u32>,
    /// Optional 1-based column number for [`TerminalLinkKind::FileLocation`].
    pub column: Option<u32>,
}

/// Detects clickable URLs, Unix/relative `path/to/file.rs:42:10` locations, and
/// Windows `C:\path\file.rs:42[:10]` locations inside a single terminal line.
///
/// Results are sorted left-to-right and guaranteed not to overlap.
#[must_use]
pub fn detect_terminal_links(line: &str) -> Vec<TerminalLink> {
    static URL_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static WIN_FILE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static UNIX_FILE_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let url_re =
        URL_RE.get_or_init(|| Regex::new(r#"(?i)\b(?:https?|ftp|file)://[^\s<>"'`]+"#).ok());
    let win_file_re = WIN_FILE_RE.get_or_init(|| {
        Regex::new(
            r#"(?P<path>[A-Za-z]:(?:\\|/)[^\s:"'<>\|\?\*\)\]\},;]+\.[A-Za-z0-9_+\-]+)(?::(?P<line>\d+)(?::(?P<col>\d+))?)?"#,
        )
        .ok()
    });
    let unix_file_re = UNIX_FILE_RE.get_or_init(|| {
        Regex::new(
            r#"(?P<path>(?:\.{1,2}/|/)?(?:[A-Za-z0-9_.\-]+/)*[A-Za-z0-9_.\-]+\.[A-Za-z0-9_+\-]+):(?P<line>\d+)(?::(?P<col>\d+))?"#,
        )
        .ok()
    });

    let mut links: Vec<TerminalLink> = Vec::new();
    let mut occupied: Vec<(usize, usize)> = Vec::new();

    if let Some(re) = url_re.as_ref() {
        for m in re.find_iter(line) {
            let trimmed = trim_url_trailing_punctuation(m.as_str());
            if trimmed.is_empty() {
                continue;
            }
            let start_byte = m.start();
            let end_byte = start_byte + trimmed.len();
            if overlaps(&occupied, start_byte, end_byte) {
                continue;
            }
            occupied.push((start_byte, end_byte));
            links.push(TerminalLink {
                kind: TerminalLinkKind::Url,
                start_byte,
                end_byte,
                start_col: byte_to_char_col(line, start_byte),
                end_col: byte_to_char_col(line, end_byte),
                raw: trimmed.to_string(),
                target: trimmed.to_string(),
                line: None,
                column: None,
            });
        }
    }

    if let Some(re) = win_file_re.as_ref() {
        for caps in re.captures_iter(line) {
            let Some(full) = caps.get(0) else {
                continue;
            };
            let Some(path_match) = caps.name("path") else {
                continue;
            };
            let start_byte = full.start();
            let end_byte = full.end();
            if overlaps(&occupied, start_byte, end_byte) {
                continue;
            }
            let line_num = caps
                .name("line")
                .and_then(|m| m.as_str().parse::<u32>().ok());
            let col_num = caps
                .name("col")
                .and_then(|m| m.as_str().parse::<u32>().ok());
            occupied.push((start_byte, end_byte));
            links.push(TerminalLink {
                kind: TerminalLinkKind::FileLocation,
                start_byte,
                end_byte,
                start_col: byte_to_char_col(line, start_byte),
                end_col: byte_to_char_col(line, end_byte),
                raw: full.as_str().to_string(),
                target: path_match.as_str().to_string(),
                line: line_num,
                column: col_num,
            });
        }
    }

    if let Some(re) = unix_file_re.as_ref() {
        for caps in re.captures_iter(line) {
            let Some(full) = caps.get(0) else {
                continue;
            };
            let Some(path_match) = caps.name("path") else {
                continue;
            };
            let start_byte = full.start();
            let end_byte = full.end();
            if overlaps(&occupied, start_byte, end_byte) {
                continue;
            }
            // Guard against matching a fragment immediately preceded by `://` or a word char.
            if start_byte > 0 {
                let prev = line[..start_byte].chars().next_back();
                if matches!(prev, Some(c) if c.is_ascii_alphanumeric() || c == ':') {
                    continue;
                }
            }
            let line_num = caps
                .name("line")
                .and_then(|m| m.as_str().parse::<u32>().ok());
            let col_num = caps
                .name("col")
                .and_then(|m| m.as_str().parse::<u32>().ok());
            occupied.push((start_byte, end_byte));
            links.push(TerminalLink {
                kind: TerminalLinkKind::FileLocation,
                start_byte,
                end_byte,
                start_col: byte_to_char_col(line, start_byte),
                end_col: byte_to_char_col(line, end_byte),
                raw: full.as_str().to_string(),
                target: path_match.as_str().to_string(),
                line: line_num,
                column: col_num,
            });
        }
    }

    links.sort_by_key(|link| link.start_byte);
    links
}

fn overlaps(occupied: &[(usize, usize)], start: usize, end: usize) -> bool {
    occupied.iter().any(|&(s, e)| start < e && end > s)
}

fn byte_to_char_col(text: &str, byte_offset: usize) -> usize {
    text.get(..byte_offset)
        .map_or(0, |prefix| prefix.chars().count())
}

fn trim_url_trailing_punctuation(mut s: &str) -> &str {
    while let Some(last) = s.chars().next_back() {
        let should_trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => {
                let opens = s.chars().filter(|&c| c == '(').count();
                let closes = s.chars().filter(|&c| c == ')').count();
                closes > opens
            }
            ']' => {
                let opens = s.chars().filter(|&c| c == '[').count();
                let closes = s.chars().filter(|&c| c == ']').count();
                closes > opens
            }
            _ => false,
        };
        if should_trim {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    s
}

/// Kitty Graphics Protocol action (`a=...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KittyAction {
    /// Transmit image data without displaying (`a=t`, protocol default).
    #[default]
    Transmit,
    /// Transmit and immediately display image (`a=T`).
    TransmitAndDisplay,
    /// Query terminal graphics support (`a=q`).
    Query,
    /// Display a previously transmitted image (`a=p`).
    Place,
    /// Delete images or placements (`a=d`).
    Delete,
    /// Transmit animation frame data (`a=f`).
    Frame,
    /// Control animation playback (`a=a`).
    Animate,
    /// Compose animation frames (`a=c`).
    Compose,
    /// Unrecognized action code.
    Unknown(char),
}

/// Kitty Graphics Protocol pixel/payload format (`f=...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KittyFormat {
    /// 24-bit RGB (`f=24`).
    Rgb24,
    /// 32-bit RGBA (`f=32`, protocol default).
    #[default]
    Rgba32,
    /// PNG encoded image (`f=100`).
    Png,
    /// Unrecognized format number.
    Unknown(u32),
}

/// Kitty Graphics Protocol transmission medium (`t=...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KittyTransmission {
    /// Direct inline base64 payload (`t=d`, protocol default).
    #[default]
    Direct,
    /// Regular filesystem path (`t=f`).
    File,
    /// Temporary file to unlink after reading (`t=t`).
    TempFile,
    /// POSIX shared memory object (`t=s`).
    SharedMemory,
    /// Unrecognized medium code.
    Unknown(char),
}

/// Error returned when parsing a Kitty Graphics Protocol APC payload fails.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum KittyGraphicsError {
    /// Payload did not begin with the Kitty Graphics `G` APC identifier.
    #[error("kitty graphics APC payload must start with 'G'")]
    MissingPrefix,
    /// A control header entry was not formatted as `key=value`.
    #[error("malformed kitty graphics control pair: '{0}'")]
    MalformedControlPair(String),
    /// A numeric control key contained a non-integer value.
    #[error("invalid integer for kitty graphics key '{key}': '{value}'")]
    InvalidInteger {
        /// Control key name.
        key: String,
        /// Offending raw value.
        value: String,
    },
}

/// Parsed Kitty Graphics Protocol APC command header and chunk payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KittyGraphicsHeader {
    /// Action requested (`a`), defaulting to [`KittyAction::Transmit`].
    pub action: KittyAction,
    /// Pixel or image format (`f`), defaulting to [`KittyFormat::Rgba32`].
    pub format: KittyFormat,
    /// Transmission medium (`t`), defaulting to [`KittyTransmission::Direct`].
    pub transmission: KittyTransmission,
    /// Explicit image identifier (`i`).
    pub image_id: Option<u32>,
    /// Client-assigned image number (`I`).
    pub image_number: Option<u32>,
    /// Placement identifier (`p`).
    pub placement_id: Option<u32>,
    /// Source image width in pixels (`s`).
    pub width: Option<u32>,
    /// Source image height in pixels (`v`).
    pub height: Option<u32>,
    /// Display width in terminal columns (`c`).
    pub columns: Option<u32>,
    /// Display height in terminal rows (`r`).
    pub rows: Option<u32>,
    /// Whether more base64 chunks follow (`m=1`).
    pub more_chunks: bool,
    /// Quiet response suppression level (`q=0|1|2`).
    pub quiet: u8,
    /// Optional compression indicator (`o`, e.g. `'z'` for zlib).
    pub compression: Option<char>,
    /// Base64-encoded chunk payload after `;` (empty when omitted).
    pub payload_base64: String,
    /// Any additional unrecognized `key=value` parameters preserved verbatim.
    pub extra_params: Vec<(String, String)>,
}

/// Parses a Kitty Graphics Protocol APC command such as
/// `G a=T,f=100,i=1;iVBORw0KGgo=` or `\x1b_Ga=T,f=100,i=1;iVBORw0KGgo=\x1b\\`.
///
/// # Errors
///
/// Returns a [`KittyGraphicsError`] if the input does not start with the `G`
/// Kitty Graphics prefix or contains malformed control pairs or invalid integers.
pub fn parse_kitty_graphics_header(apc: &str) -> Result<KittyGraphicsHeader, KittyGraphicsError> {
    let mut body = apc.trim();
    if let Some(stripped) = body.strip_prefix("\x1b_") {
        body = stripped;
    } else if let Some(stripped) = body.strip_prefix('\u{9f}') {
        body = stripped;
    }
    if let Some(stripped) = body.strip_suffix("\x1b\\") {
        body = stripped;
    } else if let Some(stripped) = body.strip_suffix('\u{9c}') {
        body = stripped;
    }

    let rest = body
        .strip_prefix('G')
        .ok_or(KittyGraphicsError::MissingPrefix)?;
    let (control_part, payload_part) = match rest.split_once(';') {
        Some((ctrl, payload)) => (ctrl.trim(), payload.trim()),
        None => (rest.trim(), ""),
    };

    let mut header = KittyGraphicsHeader {
        action: KittyAction::default(),
        format: KittyFormat::default(),
        transmission: KittyTransmission::default(),
        image_id: None,
        image_number: None,
        placement_id: None,
        width: None,
        height: None,
        columns: None,
        rows: None,
        more_chunks: false,
        quiet: 0,
        compression: None,
        payload_base64: payload_part.to_string(),
        extra_params: Vec::new(),
    };

    if control_part.is_empty() {
        return Ok(header);
    }

    for entry in control_part.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (key, value) = entry
            .split_once('=')
            .ok_or_else(|| KittyGraphicsError::MalformedControlPair(entry.to_string()))?;
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() || value.is_empty() {
            return Err(KittyGraphicsError::MalformedControlPair(entry.to_string()));
        }

        match key {
            "a" => {
                let ch = value
                    .chars()
                    .next()
                    .ok_or_else(|| KittyGraphicsError::MalformedControlPair(entry.to_string()))?;
                header.action = match ch {
                    't' => KittyAction::Transmit,
                    'T' => KittyAction::TransmitAndDisplay,
                    'q' => KittyAction::Query,
                    'p' => KittyAction::Place,
                    'd' => KittyAction::Delete,
                    'f' => KittyAction::Frame,
                    'a' => KittyAction::Animate,
                    'c' => KittyAction::Compose,
                    other => KittyAction::Unknown(other),
                };
            }
            "f" => {
                let num = parse_u32_param(key, value)?;
                header.format = match num {
                    24 => KittyFormat::Rgb24,
                    32 => KittyFormat::Rgba32,
                    100 => KittyFormat::Png,
                    other => KittyFormat::Unknown(other),
                };
            }
            "t" => {
                let ch = value
                    .chars()
                    .next()
                    .ok_or_else(|| KittyGraphicsError::MalformedControlPair(entry.to_string()))?;
                header.transmission = match ch {
                    'd' => KittyTransmission::Direct,
                    'f' => KittyTransmission::File,
                    't' => KittyTransmission::TempFile,
                    's' => KittyTransmission::SharedMemory,
                    other => KittyTransmission::Unknown(other),
                };
            }
            "i" => header.image_id = Some(parse_u32_param(key, value)?),
            "I" => header.image_number = Some(parse_u32_param(key, value)?),
            "p" => header.placement_id = Some(parse_u32_param(key, value)?),
            "s" => header.width = Some(parse_u32_param(key, value)?),
            "v" => header.height = Some(parse_u32_param(key, value)?),
            "c" => header.columns = Some(parse_u32_param(key, value)?),
            "r" => header.rows = Some(parse_u32_param(key, value)?),
            "m" => header.more_chunks = parse_u32_param(key, value)? != 0,
            "q" => {
                let q = parse_u32_param(key, value)?;
                header.quiet = u8::try_from(q).unwrap_or(u8::MAX);
            }
            "o" => {
                header.compression = value.chars().next();
            }
            _ => {
                header
                    .extra_params
                    .push((key.to_string(), value.to_string()));
            }
        }
    }

    Ok(header)
}

fn parse_u32_param(key: &str, value: &str) -> Result<u32, KittyGraphicsError> {
    value
        .parse::<u32>()
        .map_err(|_| KittyGraphicsError::InvalidInteger {
            key: key.to_string(),
            value: value.to_string(),
        })
}
