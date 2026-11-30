//! Interactive rebase plan parser, formatter, and manipulation helpers.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Command action for an entry in a `git-rebase-todo` plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RebaseAction {
    /// Use the commit as-is (`pick` / `p`).
    Pick,
    /// Use the commit, but edit the commit message (`reword` / `r`).
    Reword,
    /// Use the commit, but stop for amending (`edit` / `e`).
    Edit,
    /// Meld into previous commit, combining messages (`squash` / `s`).
    Squash,
    /// Meld into previous commit, discarding this commit's message (`fixup` / `f`).
    Fixup,
    /// Remove the commit (`drop` / `d`).
    Drop,
    /// Execute a shell command (`exec` / `x`).
    Exec,
    /// Pause the rebase for manual inspection (`break` / `b`).
    Break,
}

impl RebaseAction {
    /// Returns the canonical lowercase Git rebase-todo keyword for this action.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Reword => "reword",
            Self::Edit => "edit",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Drop => "drop",
            Self::Exec => "exec",
            Self::Break => "break",
        }
    }

    /// Parses a full or abbreviated `git-rebase-todo` action token.
    #[must_use]
    pub fn parse_token(token: &str) -> Option<Self> {
        match token {
            "p" | "pick" => Some(Self::Pick),
            "r" | "reword" => Some(Self::Reword),
            "e" | "edit" => Some(Self::Edit),
            "s" | "squash" => Some(Self::Squash),
            "f" | "fixup" => Some(Self::Fixup),
            "d" | "drop" => Some(Self::Drop),
            "x" | "exec" => Some(Self::Exec),
            "b" | "break" => Some(Self::Break),
            _ => None,
        }
    }

    /// Returns `true` if this action operates on a commit hash.
    #[must_use]
    pub const fn requires_commit(self) -> bool {
        matches!(
            self,
            Self::Pick | Self::Reword | Self::Edit | Self::Squash | Self::Fixup | Self::Drop
        )
    }
}

/// A single instruction line inside an interactive rebase plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebaseEntry {
    /// Rebase instruction action.
    pub action: RebaseAction,
    /// Commit hash for commit-targeting actions; `None` for `exec` and `break`.
    pub commit_hash: Option<String>,
    /// Commit subject, shell command (for `exec`), or empty string (for `break`).
    pub message: String,
}

/// Errors encountered while parsing, editing, or validating an interactive rebase plan.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RebaseError {
    /// Unrecognized action token on a non-comment line.
    #[error("unknown rebase action `{token}` on line {line}")]
    UnknownAction {
        /// 1-based line number where the error occurred.
        line: usize,
        /// The unrecognized token.
        token: String,
    },
    /// A commit-based action lacked a commit hash argument.
    #[error("missing commit hash for `{}` on line {line}", action.as_str())]
    MissingCommitHash {
        /// 1-based line number where the error occurred.
        line: usize,
        /// The commit-requiring action.
        action: RebaseAction,
    },
    /// An `exec` instruction lacked a command string.
    #[error("missing command for `exec` on line {line}")]
    MissingExecCommand {
        /// 1-based line number where the error occurred.
        line: usize,
    },
    /// A requested index was outside the entry list bounds.
    #[error("rebase entry index {index} out of bounds for plan of length {len}")]
    IndexOutOfBounds {
        /// Requested index.
        index: usize,
        /// Current plan length.
        len: usize,
    },
    /// Attempted to assign a commit action to a non-commit entry (`exec`/`break`) or vice versa.
    #[error("incompatible action `{}` for entry at index {index}", action.as_str())]
    IncompatibleAction {
        /// Target entry index.
        index: usize,
        /// Rejected action.
        action: RebaseAction,
    },
    /// `squash` or `fixup` appeared before any preceding kept commit.
    #[error("cannot `{}` without a preceding kept commit", action.as_str())]
    InvalidFirstAction {
        /// Offending action.
        action: RebaseAction,
    },
    /// A commit hash contained forbidden control characters or whitespace.
    #[error("invalid commit hash `{hash}` in rebase plan")]
    InvalidCommitHash {
        /// Offending commit hash value.
        hash: String,
    },
    /// A rebase entry message or command contained forbidden newline or NUL characters.
    #[error("invalid rebase entry message: {reason}")]
    InvalidMessage {
        /// Validation failure description.
        reason: &'static str,
    },
}

/// Editable interactive rebase plan wrapping a sequence of [`RebaseEntry`] items.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RebasePlan {
    /// Ordered entries in execution order (oldest commit first).
    pub entries: Vec<RebaseEntry>,
}

impl RebasePlan {
    /// Parses a `git-rebase-todo` document into a [`RebasePlan`].
    pub fn parse(content: &str) -> Result<Self, RebaseError> {
        Ok(Self {
            entries: parse_rebase_todo(content)?,
        })
    }

    /// Formats the plan back into canonical `git-rebase-todo` text.
    #[must_use]
    pub fn format(&self) -> String {
        format_rebase_todo(&self.entries)
    }

    /// Moves the entry at `from` to index `to`, preserving relative order of other entries.
    pub fn reorder(&mut self, from: usize, to: usize) -> Result<(), RebaseError> {
        reorder_rebase_entry(&mut self.entries, from, to)
    }

    /// Updates the [`RebaseAction`] of the entry at `index`.
    pub fn set_action(&mut self, index: usize, action: RebaseAction) -> Result<(), RebaseError> {
        set_rebase_action(&mut self.entries, index, action)
    }

    /// Validates that the plan has no orphaned `squash`/`fixup` instructions and no newline/NUL
    /// injection in commit hashes or entry messages.
    pub fn validate(&self) -> Result<(), RebaseError> {
        let mut has_previous_kept_commit = false;
        for entry in &self.entries {
            if contains_forbidden_line_control(&entry.message) {
                return Err(RebaseError::InvalidMessage {
                    reason: "must not contain CR, LF, or NUL characters",
                });
            }
            if entry.action.requires_commit() {
                let Some(ref hash) = entry.commit_hash else {
                    return Err(RebaseError::InvalidCommitHash {
                        hash: String::new(),
                    });
                };
                if !is_safe_commit_hash(hash) {
                    return Err(RebaseError::InvalidCommitHash { hash: hash.clone() });
                }
            } else if let Some(ref hash) = entry.commit_hash
                && !is_safe_commit_hash(hash)
            {
                return Err(RebaseError::InvalidCommitHash { hash: hash.clone() });
            }

            match entry.action {
                RebaseAction::Pick | RebaseAction::Reword | RebaseAction::Edit => {
                    has_previous_kept_commit = true;
                }
                RebaseAction::Squash | RebaseAction::Fixup => {
                    if !has_previous_kept_commit {
                        return Err(RebaseError::InvalidFirstAction {
                            action: entry.action,
                        });
                    }
                }
                RebaseAction::Drop | RebaseAction::Exec | RebaseAction::Break => {}
            }
        }
        Ok(())
    }
}

/// Parses a `git-rebase-todo` file into structured [`RebaseEntry`] items.
///
/// Blank lines and `#`-prefixed comments are skipped.
pub fn parse_rebase_todo(content: &str) -> Result<Vec<RebaseEntry>, RebaseError> {
    let mut entries = Vec::new();

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let (token, rest) = split_first_token(trimmed);
        let Some(action) = RebaseAction::parse_token(token) else {
            return Err(RebaseError::UnknownAction {
                line: line_no,
                token: token.to_owned(),
            });
        };

        match action {
            RebaseAction::Break => {
                entries.push(RebaseEntry {
                    action,
                    commit_hash: None,
                    message: String::new(),
                });
            }
            RebaseAction::Exec => {
                let cmd = rest.trim();
                if cmd.is_empty() {
                    return Err(RebaseError::MissingExecCommand { line: line_no });
                }
                if contains_forbidden_line_control(cmd) {
                    return Err(RebaseError::InvalidMessage {
                        reason: "exec command must not contain CR, LF, or NUL characters",
                    });
                }
                entries.push(RebaseEntry {
                    action,
                    commit_hash: None,
                    message: cmd.to_owned(),
                });
            }
            commit_action => {
                let (hash, subject) = split_first_token(rest.trim_start());
                if hash.is_empty() {
                    return Err(RebaseError::MissingCommitHash {
                        line: line_no,
                        action: commit_action,
                    });
                }
                if !is_safe_commit_hash(hash) {
                    return Err(RebaseError::InvalidCommitHash {
                        hash: hash.to_owned(),
                    });
                }
                let clean_subject = subject.trim_start();
                if contains_forbidden_line_control(clean_subject) {
                    return Err(RebaseError::InvalidMessage {
                        reason: "commit message must not contain CR, LF, or NUL characters",
                    });
                }
                entries.push(RebaseEntry {
                    action: commit_action,
                    commit_hash: Some(hash.to_owned()),
                    message: clean_subject.to_owned(),
                });
            }
        }
    }

    Ok(entries)
}

/// Serializes a slice of [`RebaseEntry`] items back into canonical `git-rebase-todo` text.
///
/// Strips or truncates any embedded CR/LF/NUL characters so a single entry can never inject
/// additional `git-rebase-todo` instructions (such as `exec`).
#[must_use]
pub fn format_rebase_todo(entries: &[RebaseEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        match entry.action {
            RebaseAction::Break => {
                let _ = writeln!(out, "break");
            }
            RebaseAction::Exec => {
                let safe_cmd = truncate_at_line_control(&entry.message);
                let _ = writeln!(out, "exec {safe_cmd}");
            }
            action => {
                let raw_hash = entry.commit_hash.as_deref().unwrap_or("");
                let safe_hash = sanitize_commit_hash_for_todo(raw_hash);
                let safe_msg = sanitize_subject_for_todo(&entry.message);
                if safe_msg.is_empty() {
                    let _ = writeln!(out, "{} {safe_hash}", action.as_str());
                } else {
                    let _ = writeln!(out, "{} {safe_hash} {safe_msg}", action.as_str());
                }
            }
        }
    }
    out
}

/// Moves a rebase entry from index `from` to index `to`.
pub fn reorder_rebase_entry(
    entries: &mut Vec<RebaseEntry>,
    from: usize,
    to: usize,
) -> Result<(), RebaseError> {
    let len = entries.len();
    if from >= len {
        return Err(RebaseError::IndexOutOfBounds { index: from, len });
    }
    if to >= len {
        return Err(RebaseError::IndexOutOfBounds { index: to, len });
    }
    if from == to {
        return Ok(());
    }
    let item = entries.remove(from);
    entries.insert(to, item);
    Ok(())
}

/// Changes the action of an existing rebase entry at `index`.
///
/// Commit entries can switch freely between any commit-targeting actions (`Pick`, `Reword`,
/// `Edit`, `Squash`, `Fixup`, `Drop`). Changing between commit actions and non-commit actions
/// (`Exec`/`Break`) returns [`RebaseError::IncompatibleAction`].
pub fn set_rebase_action(
    entries: &mut [RebaseEntry],
    index: usize,
    action: RebaseAction,
) -> Result<(), RebaseError> {
    let len = entries.len();
    let Some(entry) = entries.get_mut(index) else {
        return Err(RebaseError::IndexOutOfBounds { index, len });
    };

    if action.requires_commit() != entry.commit_hash.is_some() {
        return Err(RebaseError::IncompatibleAction { index, action });
    }

    entry.action = action;
    Ok(())
}

fn split_first_token(input: &str) -> (&str, &str) {
    match input.find(char::is_whitespace) {
        Some(pos) => (&input[..pos], &input[pos..]),
        None => (input, ""),
    }
}

fn contains_forbidden_line_control(input: &str) -> bool {
    input.contains(['\r', '\n', '\0'])
}

fn is_safe_commit_hash(hash: &str) -> bool {
    !hash.is_empty()
        && !hash
            .chars()
            .any(|c| matches!(c, '\r' | '\n' | '\0') || c.is_whitespace())
}

fn truncate_at_line_control(input: &str) -> &str {
    match input.find(['\r', '\n', '\0']) {
        Some(idx) => &input[..idx],
        None => input,
    }
}

fn sanitize_commit_hash_for_todo(hash: &str) -> &str {
    let idx = hash
        .find(|c: char| matches!(c, '\r' | '\n' | '\0') || c.is_whitespace())
        .unwrap_or(hash.len());
    &hash[..idx]
}

fn sanitize_subject_for_todo(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len());
    let mut prev_cr = false;
    for ch in msg.chars() {
        match ch {
            '\0' => {
                prev_cr = false;
            }
            '\r' => {
                out.push(' ');
                prev_cr = true;
            }
            '\n' => {
                if !prev_cr {
                    out.push(' ');
                }
                prev_cr = false;
            }
            other => {
                out.push(other);
                prev_cr = false;
            }
        }
    }
    out
}
