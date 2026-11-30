//! Structured editor macro AST, recorder, named library, and playback driver.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::find_replace::SearchOptions;
use crate::line_ops::{SortKind, SortOrder};
use crate::transforms::CaseKind;

/// Single structured action inside a recorded editor macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroStep {
    /// Insert literal text at the active cursor(s).
    InsertText(String),
    /// Delete one character backward (Backspace).
    DeleteBackward,
    /// Move the cursor to the start of the current line.
    MoveLineStart,
    /// Move the cursor to the end of the current line.
    MoveLineEnd,
    /// Jump to the next match of `query` using `options`.
    FindNext {
        /// Search pattern.
        query: String,
        /// Search options applied during lookup.
        options: SearchOptions,
    },
    /// Replace the next match of `query` with `replacement`.
    ReplaceNext {
        /// Search pattern.
        query: String,
        /// Replacement text.
        replacement: String,
        /// Search options applied during lookup.
        options: SearchOptions,
    },
    /// Transform the active selection's casing.
    TransformCase(CaseKind),
    /// Sort lines in the active selection.
    SortSelection {
        /// Sort comparison criterion.
        kind: SortKind,
        /// Sort direction.
        order: SortOrder,
    },
    /// Invoke a named editor command identifier.
    CustomCommand(String),
}

/// Repetition policy when replaying a macro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MacroPlayCount {
    /// Replay the macro an exact number of times.
    Times(usize),
    /// Replay the macro repeatedly until the editor reports EOF / no progress.
    UntilEof,
}

/// Named, serializable macro entry stored inside [`MacroRecorder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedMacro {
    /// Human-readable macro name.
    pub name: String,
    /// Ordered sequence of macro steps.
    pub steps: Vec<MacroStep>,
}

/// Current recording state of a [`MacroRecorder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RecorderState {
    /// Not recording steps.
    #[default]
    Idle,
    /// Actively capturing [`MacroStep`] events.
    Recording,
}

/// Records, stores, and retrieves named editor macros.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroRecorder {
    state: RecorderState,
    buffer: Vec<MacroStep>,
    last_recorded: Vec<MacroStep>,
    named: BTreeMap<String, RecordedMacro>,
}

impl MacroRecorder {
    /// Creates an idle macro recorder with an empty macro library.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the current [`RecorderState`].
    #[must_use]
    pub const fn state(&self) -> RecorderState {
        self.state
    }

    /// Returns `true` while actively recording steps.
    #[must_use]
    pub const fn is_recording(&self) -> bool {
        matches!(self.state, RecorderState::Recording)
    }

    /// Starts a fresh recording session, discarding any unfinished recording buffer.
    pub fn start(&mut self) {
        self.buffer.clear();
        self.state = RecorderState::Recording;
    }

    /// Appends `step` to the active recording buffer if currently recording.
    pub fn record_step(&mut self, step: MacroStep) {
        if self.is_recording() {
            self.buffer.push(step);
        }
    }

    /// Stops recording, updates the last-recorded buffer, and returns the captured steps.
    pub fn stop(&mut self) -> Vec<MacroStep> {
        self.state = RecorderState::Idle;
        let captured = std::mem::take(&mut self.buffer);
        self.last_recorded.clone_from(&captured);
        captured
    }

    /// Returns the steps from the most recently stopped recording session.
    #[must_use]
    pub fn last_recorded(&self) -> &[MacroStep] {
        &self.last_recorded
    }

    /// Saves the most recently recorded (or currently active) steps under `name`.
    ///
    /// Returns `None` if `name` is empty or there are no steps to save.
    pub fn save_named(&mut self, name: impl Into<String>) -> Option<&RecordedMacro> {
        let steps = if self.is_recording() && !self.buffer.is_empty() {
            self.buffer.clone()
        } else {
            self.last_recorded.clone()
        };
        self.save_steps(name, steps)
    }

    /// Saves an explicit step list under `name`.
    ///
    /// Returns `None` if `name` is empty or `steps` is empty.
    pub fn save_steps(
        &mut self,
        name: impl Into<String>,
        steps: Vec<MacroStep>,
    ) -> Option<&RecordedMacro> {
        let name = name.into();
        if name.trim().is_empty() || steps.is_empty() {
            return None;
        }
        let entry = RecordedMacro {
            name: name.clone(),
            steps,
        };
        self.named.insert(name.clone(), entry);
        self.named.get(&name)
    }

    /// Retrieves a saved macro by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&RecordedMacro> {
        self.named.get(name)
    }

    /// Removes and returns a saved macro by name.
    pub fn remove(&mut self, name: &str) -> Option<RecordedMacro> {
        self.named.remove(name)
    }

    /// Iterates over all saved macro names in lexicographical order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.named.keys().map(String::as_str)
    }

    /// Returns the number of saved named macros.
    #[must_use]
    pub fn len(&self) -> usize {
        self.named.len()
    }

    /// Returns `true` if no named macros have been saved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.named.is_empty()
    }
}

/// Executes `steps` according to `count`, invoking `apply` for each step.
///
/// Stops early if `apply` returns `false` (for example, when reaching EOF or
/// encountering a failed match) or when `max_until_eof_iterations` is reached
/// under [`MacroPlayCount::UntilEof`]. Returns the number of completed full iterations.
pub fn replay_steps(
    steps: &[MacroStep],
    count: MacroPlayCount,
    max_until_eof_iterations: usize,
    mut apply: impl FnMut(&MacroStep) -> bool,
) -> usize {
    if steps.is_empty() {
        return 0;
    }
    let limit = match count {
        MacroPlayCount::Times(n) => n,
        MacroPlayCount::UntilEof => max_until_eof_iterations,
    };
    let mut completed = 0usize;
    for _ in 0..limit {
        for step in steps {
            if !apply(step) {
                return completed;
            }
        }
        completed += 1;
    }
    completed
}
