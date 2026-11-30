//! Breakpoint management (line, conditional, hit-count, logpoint, function, data watch)
//! and `{expr}` logpoint template interpolation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Unique identifier assigned to a [`Breakpoint`] inside [`BreakpointStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BreakpointId(
    /// Numeric identifier unique within a [`BreakpointStore`].
    pub u64,
);

/// Behavioral kind of a debug breakpoint.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BreakpointKind {
    /// Standard unconditional source line breakpoint.
    Line,
    /// Stops only when the contained expression evaluates to truthy.
    Conditional(String),
    /// Stops only when the hit-count predicate (e.g., `">= 5"`, `"% 10 == 0"`) is satisfied.
    HitCount(String),
    /// Emits a formatted log message with `{expr}` interpolations without pausing execution.
    Logpoint(String),
    /// Breaks on entry to the named function or symbol.
    Function(String),
    /// Hardware/software watchpoint breaking when the watched data expression/address changes.
    DataWatch(String),
}

/// Activation state of a breakpoint (preferred over boolean flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BreakpointState {
    /// Breakpoint is active and sent to the debug adapter.
    #[default]
    Enabled,
    /// Breakpoint is retained in the store but muted during debugging.
    Disabled,
}

/// Result returned by [`BreakpointStore::toggle_line`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToggleOutcome {
    /// A new line breakpoint was inserted at the requested location.
    Added(BreakpointId),
    /// An existing line breakpoint at that location was removed.
    Removed(Breakpoint),
}

/// Complete breakpoint record tracked by [`BreakpointStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakpoint {
    /// Unique identifier within the store.
    pub id: BreakpointId,
    /// Source file path (`None` for global function or data-watch breakpoints).
    pub file: Option<PathBuf>,
    /// One-based source line number (`None` for global function or data-watch breakpoints).
    pub line: Option<u32>,
    /// Optional one-based column offset for inline breakpoints.
    pub column: Option<u32>,
    /// Breakpoint variant and predicate/template payload.
    pub kind: BreakpointKind,
    /// Whether this breakpoint is enabled or disabled.
    pub state: BreakpointState,
    /// Whether the active debug adapter has verified and bound this breakpoint.
    pub verified: bool,
    /// Observed hit counter reported during the session.
    pub hit_count: u64,
}

/// In-memory store managing source, function, and data-watch breakpoints.
#[derive(Debug, Clone)]
pub struct BreakpointStore {
    next_id: u64,
    items: BTreeMap<BreakpointId, Breakpoint>,
}

impl Default for BreakpointStore {
    fn default() -> Self {
        Self::new()
    }
}

impl BreakpointStore {
    /// Creates an empty [`BreakpointStore`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: BTreeMap::new(),
        }
    }

    /// Adds a breakpoint of any [`BreakpointKind`] and returns its [`BreakpointId`].
    pub fn add(
        &mut self,
        file: Option<PathBuf>,
        line: Option<u32>,
        kind: BreakpointKind,
    ) -> BreakpointId {
        let id = BreakpointId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let bp = Breakpoint {
            id,
            file,
            line,
            column: None,
            kind,
            state: BreakpointState::Enabled,
            verified: false,
            hit_count: 0,
        };
        self.items.insert(id, bp);
        id
    }

    /// Convenience helper adding an unconditional [`BreakpointKind::Line`] breakpoint.
    pub fn add_line(&mut self, file: impl Into<PathBuf>, line: u32) -> BreakpointId {
        self.add(Some(file.into()), Some(line), BreakpointKind::Line)
    }

    /// Removes and returns the breakpoint identified by `id`, if present.
    pub fn remove(&mut self, id: BreakpointId) -> Option<Breakpoint> {
        self.items.remove(&id)
    }

    /// Toggles a breakpoint on `(file, line)`: removes an existing breakpoint on that line
    /// or inserts a new [`BreakpointKind::Line`] breakpoint if none exists.
    pub fn toggle_line(&mut self, file: impl Into<PathBuf>, line: u32) -> ToggleOutcome {
        let file_path = file.into();
        let existing_id = self
            .items
            .values()
            .find(|bp| bp.file.as_deref() == Some(file_path.as_path()) && bp.line == Some(line))
            .map(|bp| bp.id);

        if let Some(id) = existing_id
            && let Some(removed) = self.items.remove(&id)
        {
            return ToggleOutcome::Removed(removed);
        }

        let id = self.add_line(file_path, line);
        ToggleOutcome::Added(id)
    }

    /// Sets the [`BreakpointState`] of breakpoint `id`, returning `true` if found.
    pub fn set_state(&mut self, id: BreakpointId, state: BreakpointState) -> bool {
        if let Some(bp) = self.items.get_mut(&id) {
            bp.state = state;
            true
        } else {
            false
        }
    }

    /// Enables breakpoint `id`, returning `true` if found.
    pub fn enable(&mut self, id: BreakpointId) -> bool {
        self.set_state(id, BreakpointState::Enabled)
    }

    /// Disables breakpoint `id`, returning `true` if found.
    pub fn disable(&mut self, id: BreakpointId) -> bool {
        self.set_state(id, BreakpointState::Disabled)
    }

    /// Retrieves an immutable reference to breakpoint `id`.
    #[must_use]
    pub fn get(&self, id: BreakpointId) -> Option<&Breakpoint> {
        self.items.get(&id)
    }

    /// Returns the total number of breakpoints stored.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when no breakpoints are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Returns all stored breakpoints ordered by [`BreakpointId`].
    #[must_use]
    pub fn all(&self) -> Vec<&Breakpoint> {
        self.items.values().collect()
    }

    /// Returns all breakpoints associated with `file`, sorted by `(line, id)`.
    #[must_use]
    pub fn for_file(&self, file: &Path) -> Vec<&Breakpoint> {
        let mut list: Vec<&Breakpoint> = self
            .items
            .values()
            .filter(|bp| bp.file.as_deref() == Some(file))
            .collect();
        list.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// Returns only enabled breakpoints associated with `file`, sorted by `(line, id)`.
    #[must_use]
    pub fn enabled_for_file(&self, file: &Path) -> Vec<&Breakpoint> {
        self.for_file(file)
            .into_iter()
            .filter(|bp| bp.state == BreakpointState::Enabled)
            .collect()
    }

    /// Returns all [`BreakpointKind::Function`] breakpoints.
    #[must_use]
    pub fn function_breakpoints(&self) -> Vec<&Breakpoint> {
        self.items
            .values()
            .filter(|bp| matches!(bp.kind, BreakpointKind::Function(_)))
            .collect()
    }

    /// Returns all [`BreakpointKind::DataWatch`] breakpoints.
    #[must_use]
    pub fn data_watch_breakpoints(&self) -> Vec<&Breakpoint> {
        self.items
            .values()
            .filter(|bp| matches!(bp.kind, BreakpointKind::DataWatch(_)))
            .collect()
    }

    /// Removes all breakpoints belonging to `file` and returns the count removed.
    pub fn clear_file(&mut self, file: &Path) -> usize {
        let before = self.items.len();
        self.items.retain(|_, bp| bp.file.as_deref() != Some(file));
        before - self.items.len()
    }
}

/// Extracts all `{expr}` placeholder expressions from a DAP logpoint template string.
///
/// Escaped braces (`{{` and `}}`) are ignored, and nested braces inside an expression
/// (e.g., `{Point { x: 1 }}`) are balanced properly.
#[must_use]
pub fn extract_logpoint_expressions(template: &str) -> Vec<String> {
    let mut expressions = Vec::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                i += 2;
                continue;
            }
            if let Some((expr, next_idx)) = read_balanced_expression(&chars, i + 1) {
                let trimmed = expr.trim();
                if !trimmed.is_empty() {
                    expressions.push(trimmed.to_owned());
                }
                i = next_idx;
                continue;
            }
        }
        i += 1;
    }

    expressions
}

/// Interpolates a DAP logpoint message template by evaluating every `{expr}` placeholder.
///
/// - `{{` renders as literal `{` and `}}` renders as literal `}`.
/// - `{expr}` passes `expr.trim()` to `evaluator`: `Ok(value)` substitutes `value`,
///   while `Err(reason)` substitutes `<error: {reason}>`.
/// - Unclosed `{` delimiters are preserved verbatim so malformed templates never panic.
pub fn interpolate_logpoint<F>(template: &str, mut evaluator: F) -> String
where
    F: FnMut(&str) -> Result<String, String>,
{
    let mut out = String::with_capacity(template.len());
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        match chars[i] {
            '{' => {
                if i + 1 < chars.len() && chars[i + 1] == '{' {
                    out.push('{');
                    i += 2;
                } else if let Some((expr, next_idx)) = read_balanced_expression(&chars, i + 1) {
                    let trimmed = expr.trim();
                    match evaluator(trimmed) {
                        Ok(val) => out.push_str(&val),
                        Err(reason) => {
                            out.push_str("<error: ");
                            out.push_str(&reason);
                            out.push('>');
                        }
                    }
                    i = next_idx;
                } else {
                    out.push('{');
                    i += 1;
                }
            }
            '}' => {
                if i + 1 < chars.len() && chars[i + 1] == '}' {
                    out.push('}');
                    i += 2;
                } else {
                    out.push('}');
                    i += 1;
                }
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }

    out
}

/// Convenience wrapper around [`interpolate_logpoint`] backed by a static key-value map.
#[must_use]
pub fn interpolate_logpoint_map(template: &str, values: &BTreeMap<String, String>) -> String {
    interpolate_logpoint(template, |expr| {
        values
            .get(expr)
            .cloned()
            .ok_or_else(|| format!("undefined `{expr}`"))
    })
}

fn read_balanced_expression(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut depth = 1usize;
    let mut idx = start;
    let mut expr = String::new();

    while idx < chars.len() {
        let ch = chars[idx];
        match ch {
            '{' => {
                depth += 1;
                expr.push(ch);
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((expr, idx + 1));
                }
                expr.push(ch);
            }
            _ => expr.push(ch),
        }
        idx += 1;
    }

    None
}
