//! Local inline review comments and document snapshot history engines for Typst workspaces.
//!
//! Stores review annotations and per-file version snapshots as human-readable JSON under
//! `<workspace_root>/.ecclesia/` with zero network access and deterministic behavior.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Relative directory under a workspace root where Ecclesia stores local review metadata.
const ECCLESIA_DIR: &str = ".ecclesia";

/// Filename for persisted inline review comments inside `.ecclesia/`.
const REVIEW_COMMENTS_FILE: &str = "review_comments.json";

/// Filename for persisted document snapshot history inside `.ecclesia/`.
const SNAPSHOT_HISTORY_FILE: &str = "snapshot_history.json";

/// Maximum number of retained snapshots per `file_key`.
pub const MAX_SNAPSHOTS_PER_FILE: usize = 40;

/// Maximum number of lines emitted into [`SnapshotDiffSummary::preview_lines`].
const MAX_DIFF_PREVIEW_LINES: usize = 64;

/// Maximum `old_lines.len() * new_lines.len()` DP table cells before falling back to linear diff.
const MAX_LCS_CELLS: usize = 250_000;

/// Errors returned while loading or saving [`ReviewCommentStore`] or [`SnapshotHistoryStore`].
#[derive(Debug, Error)]
pub enum ReviewStoreError {
    /// Filesystem I/O failure when creating `.ecclesia/`, reading, or writing JSON files.
    #[error("review store I/O error at `{path}`: {source}")]
    Io {
        /// Target file or directory path.
        path: PathBuf,
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Failed to serialize or deserialize JSON store contents.
    #[error("review store JSON error at `{path}`: {source}")]
    Json {
        /// Target JSON file path.
        path: PathBuf,
        /// Underlying `serde_json` error.
        #[source]
        source: serde_json::Error,
    },
}

/// A threaded reply attached to a [`ReviewComment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentReply {
    /// Stable unique reply identifier (for example `"r-2"`).
    pub id: String,
    /// Display name of the reply author.
    pub author: String,
    /// Plain-text or Markdown reply body.
    pub body: String,
    /// UTC creation timestamp in whole Unix seconds.
    pub created_unix_s: u64,
}

/// An inline review annotation anchored to a 0-based line/column span in a workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    /// Stable unique comment identifier (for example `"c-1"`).
    pub id: String,
    /// Workspace-relative file key identifying the annotated document.
    pub file_key: String,
    /// 0-based starting line of the annotated range.
    pub start_line: u32,
    /// 0-based starting column of the annotated range.
    pub start_col: u32,
    /// 0-based ending line of the annotated range (inclusive).
    pub end_line: u32,
    /// 0-based ending column of the annotated range.
    pub end_col: u32,
    /// Quoted source excerpt captured when the comment was created.
    pub quote: String,
    /// Display name of the comment author.
    pub author: String,
    /// Review comment body text.
    pub body: String,
    /// UTC creation timestamp in whole Unix seconds.
    pub created_unix_s: u64,
    /// Whether the review thread has been marked resolved.
    pub resolved: bool,
    /// Ordered follow-up replies in this thread.
    #[serde(default)]
    pub replies: Vec<CommentReply>,
}

/// Local JSON-backed store for inline Typst document review comments and replies.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReviewCommentStore {
    comments: Vec<ReviewComment>,
    #[serde(default)]
    next_seq: u64,
}

impl ReviewCommentStore {
    /// Creates an empty in-memory review comment store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads persisted review comments from `<workspace_root>/.ecclesia/review_comments.json`.
    ///
    /// Returns an empty store if the file does not exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`ReviewStoreError::Io`] on unreadable files or [`ReviewStoreError::Json`] if
    /// the stored JSON payload is malformed.
    pub fn load(workspace_root: &Path) -> Result<Self, ReviewStoreError> {
        let path = review_comments_path(workspace_root);
        let raw = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => return Err(ReviewStoreError::Io { path, source }),
        };
        let mut store: Self =
            serde_json::from_str(&raw).map_err(|source| ReviewStoreError::Json { path, source })?;
        store.sync_next_seq();
        Ok(store)
    }

    /// Persists all review comments to `<workspace_root>/.ecclesia/review_comments.json`.
    ///
    /// # Errors
    ///
    /// Returns [`ReviewStoreError::Io`] or [`ReviewStoreError::Json`] if directory creation,
    /// serialization, or atomic write fails.
    pub fn save(&self, workspace_root: &Path) -> Result<(), ReviewStoreError> {
        let path = review_comments_path(workspace_root);
        write_json_pretty(&path, self)
    }

    /// Adds a new unresolved [`ReviewComment`] anchored to `(start_line, start_col)..(end_line, end_col)`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_comment(
        &mut self,
        file_key: impl Into<String>,
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
        quote: impl Into<String>,
        author: impl Into<String>,
        body: impl Into<String>,
    ) -> ReviewComment {
        self.next_seq = self.next_seq.saturating_add(1);
        let (norm_start_line, norm_start_col, norm_end_line, norm_end_col) =
            if (end_line, end_col) < (start_line, start_col) {
                (end_line, end_col, start_line, start_col)
            } else {
                (start_line, start_col, end_line, end_col)
            };

        let comment = ReviewComment {
            id: format!("c-{}", self.next_seq),
            file_key: file_key.into(),
            start_line: norm_start_line,
            start_col: norm_start_col,
            end_line: norm_end_line,
            end_col: norm_end_col,
            quote: quote.into(),
            author: author.into(),
            body: body.into(),
            created_unix_s: current_unix_seconds(),
            resolved: false,
            replies: Vec::new(),
        };
        self.comments.push(comment.clone());
        comment
    }

    /// Appends a [`CommentReply`] to the comment matching `comment_id`.
    ///
    /// Returns `None` if no comment with `comment_id` exists.
    pub fn add_reply(
        &mut self,
        comment_id: &str,
        author: impl Into<String>,
        body: impl Into<String>,
    ) -> Option<CommentReply> {
        let idx = self.comments.iter().position(|c| c.id == comment_id)?;
        self.next_seq = self.next_seq.saturating_add(1);
        let reply = CommentReply {
            id: format!("r-{}", self.next_seq),
            author: author.into(),
            body: body.into(),
            created_unix_s: current_unix_seconds(),
        };
        self.comments[idx].replies.push(reply.clone());
        Some(reply)
    }

    /// Updates the resolved flag of the comment matching `comment_id`.
    ///
    /// Returns `true` if the comment was found and updated.
    pub fn set_resolved(&mut self, comment_id: &str, resolved: bool) -> bool {
        if let Some(comment) = self.comments.iter_mut().find(|c| c.id == comment_id) {
            comment.resolved = resolved;
            true
        } else {
            false
        }
    }

    /// Removes the comment matching `comment_id` from the store.
    ///
    /// Returns `true` if a comment was removed.
    pub fn delete_comment(&mut self, comment_id: &str) -> bool {
        let before = self.comments.len();
        self.comments.retain(|c| c.id != comment_id);
        self.comments.len() != before
    }

    /// Returns all review comments belonging to `file_key`, ordered by anchor position.
    #[must_use]
    pub fn comments_for_file(&self, file_key: &str) -> Vec<&ReviewComment> {
        let mut out: Vec<&ReviewComment> = self
            .comments
            .iter()
            .filter(|c| c.file_key == file_key)
            .collect();
        out.sort_by_key(|c| (c.start_line, c.start_col, c.created_unix_s));
        out
    }

    /// Returns all stored review comments across every file in insertion order.
    #[must_use]
    pub fn all_comments(&self) -> &[ReviewComment] {
        &self.comments
    }

    /// Adjusts anchored line spans for `file_key` after lines are inserted (`line_delta > 0`)
    /// or deleted (`line_delta < 0`) starting at 0-based `edit_line`.
    pub fn adjust_for_line_edit(&mut self, file_key: &str, edit_line: u32, line_delta: i32) {
        if line_delta == 0 {
            return;
        }
        for comment in &mut self.comments {
            if comment.file_key != file_key {
                continue;
            }
            if line_delta > 0 {
                let add = line_delta.unsigned_abs();
                if comment.start_line >= edit_line {
                    comment.start_line = comment.start_line.saturating_add(add);
                    comment.end_line = comment.end_line.saturating_add(add);
                } else if comment.end_line >= edit_line {
                    comment.end_line = comment.end_line.saturating_add(add);
                }
            } else {
                let del = line_delta.unsigned_abs();
                if comment.start_line >= edit_line {
                    comment.start_line = comment.start_line.saturating_sub(del).max(edit_line);
                    comment.end_line = comment.end_line.saturating_sub(del).max(comment.start_line);
                } else if comment.end_line >= edit_line {
                    let floor = edit_line.saturating_sub(1).max(comment.start_line);
                    comment.end_line = comment.end_line.saturating_sub(del).max(floor);
                }
            }
        }
    }

    fn sync_next_seq(&mut self) {
        let mut max_seen = self.next_seq;
        for c in &self.comments {
            if let Some(n) = parse_seq_suffix(&c.id) {
                max_seen = max_seen.max(n);
            }
            for r in &c.replies {
                if let Some(n) = parse_seq_suffix(&r.id) {
                    max_seen = max_seen.max(n);
                }
            }
        }
        self.next_seq = max_seen;
    }
}

/// A point-in-time local snapshot of a Typst source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSnapshot {
    /// Monotonically increasing snapshot identifier.
    pub id: u64,
    /// Workspace-relative file key identifying the snapshotted document.
    pub file_key: String,
    /// Human-readable snapshot label (e.g. `"Auto-save"`, `"Before thesis revision"`).
    pub label: String,
    /// UTC capture timestamp in whole Unix seconds.
    pub timestamp_unix_s: u64,
    /// Full UTF-8 document text captured in this snapshot.
    pub content: String,
    /// Cached line count of `content`.
    pub line_count: usize,
    /// Cached Unicode scalar character count of `content`.
    pub char_count: usize,
}

/// Line-level diff summary comparing a [`DocumentSnapshot`] against current document text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SnapshotDiffSummary {
    /// Total lines added in `current_content` relative to `snapshot.content`.
    pub added_lines: usize,
    /// Total lines removed from `snapshot.content` relative to `current_content`.
    pub removed_lines: usize,
    /// Unified-style diff preview lines prefixed with `"+ "` or `"- "` (capped for UI display).
    pub preview_lines: Vec<String>,
}

/// Local JSON-backed store retaining up to [`MAX_SNAPSHOTS_PER_FILE`] snapshots per document.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SnapshotHistoryStore {
    snapshots: Vec<DocumentSnapshot>,
    #[serde(default)]
    next_id: u64,
}

impl SnapshotHistoryStore {
    /// Creates an empty in-memory snapshot history store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads persisted snapshots from `<workspace_root>/.ecclesia/snapshot_history.json`.
    ///
    /// Returns an empty store if the file does not exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`ReviewStoreError::Io`] on unreadable files or [`ReviewStoreError::Json`] if
    /// the stored JSON payload is malformed.
    pub fn load(workspace_root: &Path) -> Result<Self, ReviewStoreError> {
        let path = snapshot_history_path(workspace_root);
        let raw = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => return Err(ReviewStoreError::Io { path, source }),
        };
        let mut store: Self =
            serde_json::from_str(&raw).map_err(|source| ReviewStoreError::Json { path, source })?;
        store.sync_next_id();
        Ok(store)
    }

    /// Persists all snapshots to `<workspace_root>/.ecclesia/snapshot_history.json`.
    ///
    /// # Errors
    ///
    /// Returns [`ReviewStoreError::Io`] or [`ReviewStoreError::Json`] if directory creation,
    /// serialization, or file write fails.
    pub fn save(&self, workspace_root: &Path) -> Result<(), ReviewStoreError> {
        let path = snapshot_history_path(workspace_root);
        write_json_pretty(&path, self)
    }

    /// Records a new [`DocumentSnapshot`] for `file_key` unless its content matches the most
    /// recent snapshot already recorded for `file_key`.
    ///
    /// Automatically evicts the oldest snapshots for `file_key` when more than
    /// [`MAX_SNAPSHOTS_PER_FILE`] (40) snapshots accumulate for that file.
    pub fn record_snapshot(
        &mut self,
        file_key: impl Into<String>,
        label: impl Into<String>,
        content: impl Into<String>,
    ) -> Option<DocumentSnapshot> {
        let file_key = file_key.into();
        let content = content.into();

        // Deduplicate identical consecutive content for the same file.
        if let Some(latest) = self
            .snapshots
            .iter()
            .filter(|s| s.file_key == file_key)
            .max_by_key(|s| s.id)
            && latest.content == content
        {
            return None;
        }

        self.next_id = self.next_id.saturating_add(1);
        let line_count = if content.is_empty() {
            0
        } else {
            content.lines().count()
        };
        let char_count = content.chars().count();

        let snapshot = DocumentSnapshot {
            id: self.next_id,
            file_key: file_key.clone(),
            label: label.into(),
            timestamp_unix_s: current_unix_seconds(),
            content,
            line_count,
            char_count,
        };
        self.snapshots.push(snapshot.clone());

        // Enforce per-file cap by removing the oldest snapshot(s) for `file_key`.
        let file_count = self
            .snapshots
            .iter()
            .filter(|s| s.file_key == file_key)
            .count();
        if file_count > MAX_SNAPSHOTS_PER_FILE {
            let mut to_remove = file_count - MAX_SNAPSHOTS_PER_FILE;
            self.snapshots.retain(|s| {
                if s.file_key == file_key && to_remove > 0 {
                    to_remove -= 1;
                    false
                } else {
                    true
                }
            });
        }

        Some(snapshot)
    }

    /// Returns all snapshots for `file_key` ordered newest-first (descending snapshot ID).
    #[must_use]
    pub fn snapshots_for_file(&self, file_key: &str) -> Vec<&DocumentSnapshot> {
        let mut out: Vec<&DocumentSnapshot> = self
            .snapshots
            .iter()
            .filter(|s| s.file_key == file_key)
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.id));
        out
    }

    /// Looks up a snapshot by its unique numeric `id` (for restore or comparison).
    #[must_use]
    pub fn snapshot_by_id(&self, id: u64) -> Option<&DocumentSnapshot> {
        self.snapshots.iter().find(|s| s.id == id)
    }

    /// Computes a line-level [`SnapshotDiffSummary`] comparing `snapshot.content` (baseline)
    /// against `current_content`.
    #[must_use]
    pub fn diff_against(snapshot: &DocumentSnapshot, current_content: &str) -> SnapshotDiffSummary {
        let old_lines: Vec<&str> = snapshot.content.lines().collect();
        let new_lines: Vec<&str> = current_content.lines().collect();

        if old_lines == new_lines {
            return SnapshotDiffSummary::default();
        }

        // Trim common prefix and suffix to keep LCS fast even on large documents.
        let prefix = old_lines
            .iter()
            .zip(new_lines.iter())
            .take_while(|(a, b)| a == b)
            .count();

        let old_rem = &old_lines[prefix..];
        let new_rem = &new_lines[prefix..];
        let suffix = old_rem
            .iter()
            .rev()
            .zip(new_rem.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();

        let old_mid = &old_rem[..old_rem.len() - suffix];
        let new_mid = &new_rem[..new_rem.len() - suffix];

        if old_mid.len().saturating_mul(new_mid.len()) <= MAX_LCS_CELLS {
            diff_lcs(old_mid, new_mid)
        } else {
            diff_fallback_linear(old_mid, new_mid)
        }
    }

    fn sync_next_id(&mut self) {
        let max_id = self.snapshots.iter().map(|s| s.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(max_id);
    }
}

fn diff_lcs(old_lines: &[&str], new_lines: &[&str]) -> SnapshotDiffSummary {
    let m = old_lines.len();
    let n = new_lines.len();
    let cols = n + 1;
    let mut dp = vec![0u32; (m + 1) * cols];

    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * cols + j] = if old_lines[i] == new_lines[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut summary = SnapshotDiffSummary::default();
    let mut i = 0usize;
    let mut j = 0usize;
    while i < m && j < n {
        if old_lines[i] == new_lines[j] {
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            summary.removed_lines += 1;
            if summary.preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
                summary.preview_lines.push(format!("- {}", old_lines[i]));
            }
            i += 1;
        } else {
            summary.added_lines += 1;
            if summary.preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
                summary.preview_lines.push(format!("+ {}", new_lines[j]));
            }
            j += 1;
        }
    }
    while i < m {
        summary.removed_lines += 1;
        if summary.preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
            summary.preview_lines.push(format!("- {}", old_lines[i]));
        }
        i += 1;
    }
    while j < n {
        summary.added_lines += 1;
        if summary.preview_lines.len() < MAX_DIFF_PREVIEW_LINES {
            summary.preview_lines.push(format!("+ {}", new_lines[j]));
        }
        j += 1;
    }

    summary
}

fn diff_fallback_linear(old_lines: &[&str], new_lines: &[&str]) -> SnapshotDiffSummary {
    let mut summary = SnapshotDiffSummary {
        added_lines: new_lines.len(),
        removed_lines: old_lines.len(),
        preview_lines: Vec::new(),
    };
    for &line in old_lines {
        if summary.preview_lines.len() >= MAX_DIFF_PREVIEW_LINES / 2 {
            break;
        }
        summary.preview_lines.push(format!("- {line}"));
    }
    for &line in new_lines {
        if summary.preview_lines.len() >= MAX_DIFF_PREVIEW_LINES {
            break;
        }
        summary.preview_lines.push(format!("+ {line}"));
    }
    summary
}

fn review_comments_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(ECCLESIA_DIR).join(REVIEW_COMMENTS_FILE)
}

fn snapshot_history_path(workspace_root: &Path) -> PathBuf {
    workspace_root
        .join(ECCLESIA_DIR)
        .join(SNAPSHOT_HISTORY_FILE)
}

fn write_json_pretty<T: Serialize>(path: &Path, value: &T) -> Result<(), ReviewStoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| ReviewStoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| ReviewStoreError::Json {
        path: path.to_path_buf(),
        source,
    })?;
    fs::write(path, bytes).map_err(|source| ReviewStoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn parse_seq_suffix(id: &str) -> Option<u64> {
    id.rsplit_once('-')?.1.parse::<u64>().ok()
}

fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_review_{tag}_{}_{}",
            std::process::id(),
            current_unix_seconds()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn review_comments_crud_persistence_and_threading() {
        let ws = temp_workspace("comments_crud");

        // Missing file loads cleanly as empty store.
        let mut store = ReviewCommentStore::load(&ws).unwrap();
        assert!(store.all_comments().is_empty());

        let c1 = store.add_comment(
            "chapters/intro.typ",
            10,
            2,
            12,
            15,
            "As shown in Eq. (1)",
            "Reviewer A",
            "Please clarify the boundary condition.",
        );
        let c2 = store.add_comment(
            "chapters/intro.typ",
            3,
            0,
            3,
            18,
            "= Introduction",
            "Reviewer B",
            "Tighten the opening sentence.",
        );
        let _other_file = store.add_comment(
            "chapters/methods.typ",
            1,
            0,
            2,
            0,
            "Sample size",
            "Reviewer A",
            "Add confidence intervals.",
        );

        let reply = store
            .add_reply(&c1.id, "Author", "Clarified in section 2.1.")
            .unwrap();
        assert_eq!(reply.author, "Author");
        assert!(store.set_resolved(&c1.id, true));
        assert!(!store.set_resolved("nonexistent", true));

        // Sorted by anchor position within file.
        let intro_comments = store.comments_for_file("chapters/intro.typ");
        assert_eq!(intro_comments.len(), 2);
        assert_eq!(intro_comments[0].id, c2.id);
        assert_eq!(intro_comments[1].id, c1.id);
        assert!(intro_comments[1].resolved);
        assert_eq!(intro_comments[1].replies.len(), 1);

        // Save and reload roundtrip.
        store.save(&ws).unwrap();
        let mut reloaded = ReviewCommentStore::load(&ws).unwrap();
        assert_eq!(reloaded.all_comments().len(), 3);
        let reloaded_intro = reloaded.comments_for_file("chapters/intro.typ");
        assert_eq!(
            reloaded_intro[1].replies[0].body,
            "Clarified in section 2.1."
        );

        // Deleting removes only target comment.
        assert!(reloaded.delete_comment(&c2.id));
        assert!(!reloaded.delete_comment(&c2.id));
        assert_eq!(reloaded.comments_for_file("chapters/intro.typ").len(), 1);

        // Next generated ID does not collide after reload.
        let c4 = reloaded.add_comment("chapters/intro.typ", 20, 0, 20, 5, "x", "A", "Note");
        assert_ne!(c4.id, c1.id);
        assert_ne!(c4.id, c2.id);

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn review_comments_adjust_spans_for_line_insertions_and_deletions() {
        let mut store = ReviewCommentStore::new();
        let before = store.add_comment("main.typ", 1, 0, 2, 10, "a", "U", "Before edit");
        let straddling = store.add_comment("main.typ", 4, 0, 8, 5, "b", "U", "Straddling");
        let after = store.add_comment("main.typ", 10, 0, 12, 4, "c", "U", "After edit");
        let other = store.add_comment("other.typ", 10, 0, 12, 4, "d", "U", "Other file");

        // Insert 3 lines at line 6.
        store.adjust_for_line_edit("main.typ", 6, 3);
        let get = |s: &ReviewCommentStore, id: &str| {
            let c = s.all_comments().iter().find(|c| c.id == id).unwrap();
            (c.start_line, c.end_line)
        };
        assert_eq!(get(&store, &before.id), (1, 2));
        assert_eq!(get(&store, &straddling.id), (4, 11));
        assert_eq!(get(&store, &after.id), (13, 15));
        assert_eq!(get(&store, &other.id), (10, 12));

        // Delete 2 lines at line 5.
        store.adjust_for_line_edit("main.typ", 5, -2);
        assert_eq!(get(&store, &before.id), (1, 2));
        assert_eq!(get(&store, &straddling.id), (4, 9));
        assert_eq!(get(&store, &after.id), (11, 13));
        assert_eq!(get(&store, &other.id), (10, 12));
    }

    #[test]
    fn snapshot_history_deduplicates_caps_at_40_persists_and_diffs() {
        let ws = temp_workspace("snapshots");
        let mut store = SnapshotHistoryStore::load(&ws).unwrap();

        let s1 = store
            .record_snapshot("main.typ", "Initial", "= Title\nLine A\nLine B\n")
            .unwrap();
        assert_eq!(s1.line_count, 3);
        assert_eq!(s1.char_count, "= Title\nLine A\nLine B\n".chars().count());

        // Identical consecutive snapshot is deduplicated.
        assert!(
            store
                .record_snapshot("main.typ", "Duplicate", "= Title\nLine A\nLine B\n")
                .is_none()
        );

        // Diff against modified content accurately reports added and removed lines.
        let current = "= Title\nLine A edited\nLine B\nLine C\n";
        let diff = SnapshotHistoryStore::diff_against(&s1, current);
        assert_eq!(diff.removed_lines, 1);
        assert_eq!(diff.added_lines, 2);
        assert!(diff.preview_lines.contains(&"- Line A".to_owned()));
        assert!(diff.preview_lines.contains(&"+ Line A edited".to_owned()));
        assert!(diff.preview_lines.contains(&"+ Line C".to_owned()));

        // Record another file to confirm per-file capping does not evict other files.
        let other = store.record_snapshot("bib.typ", "Refs", "@entry").unwrap();

        // Push 45 more distinct snapshots for `main.typ` -> capped at 40.
        for idx in 1..=45 {
            let content = format!("= Revision {idx}\nBody {idx}\n");
            let recorded = store.record_snapshot("main.typ", format!("Rev {idx}"), content);
            assert!(recorded.is_some());
        }

        let main_snaps = store.snapshots_for_file("main.typ");
        assert_eq!(main_snaps.len(), MAX_SNAPSHOTS_PER_FILE);
        // Newest-first ordering: Revision 45 first, Revision 6 last.
        assert!(main_snaps[0].content.contains("Revision 45"));
        assert!(
            main_snaps[MAX_SNAPSHOTS_PER_FILE - 1]
                .content
                .contains("Revision 6")
        );
        assert_eq!(store.snapshots_for_file("bib.typ").len(), 1);

        // Save, reload, and verify snapshot restore lookup by ID.
        store.save(&ws).unwrap();
        let reloaded = SnapshotHistoryStore::load(&ws).unwrap();
        assert_eq!(
            reloaded.snapshots_for_file("main.typ").len(),
            MAX_SNAPSHOTS_PER_FILE
        );
        let restored = reloaded.snapshot_by_id(other.id).unwrap();
        assert_eq!(restored.content, "@entry");

        let _ = fs::remove_dir_all(&ws);
    }
}
