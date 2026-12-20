//! Typed pull request, review, issue, CI pipeline models, offline `#123`/`!45` reference
//! extraction, and zero-cloud Private Git Sync manifest helpers.

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Lifecycle state of a pull request or merge request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PullRequestState {
    /// Open and ready for review.
    Open,
    /// Open in draft / work-in-progress state.
    Draft,
    /// Merged into the target branch.
    Merged,
    /// Closed without merging.
    Closed,
}

/// Summary metadata for a forge pull request or GitLab merge request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSummary {
    /// Numeric PR number or GitLab MR IID.
    pub number: u64,
    /// Pull request title.
    pub title: String,
    /// Author username or handle.
    pub author: String,
    /// Source (head) branch name.
    pub source_branch: String,
    /// Target (base) branch name.
    pub target_branch: String,
    /// Current PR lifecycle state.
    pub state: PullRequestState,
    /// Whether the PR is marked as draft.
    pub is_draft: bool,
    /// Number of submitted reviews.
    pub review_count: u32,
    /// Optional web URL for opening in a browser.
    pub url: Option<String>,
}

/// Verdict submitted when finishing a code review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReviewVerdict {
    /// Approve the pull/merge request.
    Approve,
    /// Block merging until requested changes are addressed.
    RequestChanges,
    /// Submit general review comments without approving or blocking.
    Comment,
}

/// A single comment inside a code review [`ReviewThread`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    /// Provider-assigned comment identifier.
    pub id: String,
    /// Comment author handle.
    pub author: String,
    /// Markdown comment body.
    pub body: String,
    /// ISO-8601 creation timestamp string.
    pub created_at: String,
}

/// An inline diff review thread anchored to a file and line number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    /// Provider-assigned thread identifier.
    pub id: String,
    /// Repository-relative path of the reviewed file.
    pub file_path: String,
    /// 1-based line number in the diff side where the thread is anchored.
    pub line: u32,
    /// Whether this review thread has been marked resolved.
    pub resolved: bool,
    /// Chronological comments belonging to this thread.
    pub comments: Vec<ReviewComment>,
}

/// Strategy used when merging a pull/merge request on a forge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MergeMethod {
    /// Standard merge commit.
    Merge,
    /// Squash all commits into a single commit on the target branch.
    Squash,
    /// Rebase commits linearly onto the target branch.
    Rebase,
}

/// Lifecycle state of an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IssueState {
    /// Issue is open.
    Open,
    /// Issue is closed.
    Closed,
}

/// Summary metadata for a forge issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueSummary {
    /// Issue number.
    pub number: u64,
    /// Issue title.
    pub title: String,
    /// Author handle.
    pub author: String,
    /// Open or closed state.
    pub state: IssueState,
    /// Attached label names.
    pub labels: Vec<String>,
    /// Optional milestone name.
    pub milestone: Option<String>,
    /// Optional web URL for opening in a browser.
    pub url: Option<String>,
}

/// Execution status of a CI/CD pipeline or workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PipelineStatus {
    /// Waiting in queue for a runner.
    Queued,
    /// Actively executing.
    Running,
    /// Completed with all required checks passing.
    Succeeded,
    /// Completed with one or more failed jobs.
    Failed,
    /// Canceled before completion.
    Canceled,
    /// Skipped by workflow rules.
    Skipped,
}

/// Summary metadata for a CI/CD pipeline or workflow run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRun {
    /// Provider-assigned run identifier.
    pub id: String,
    /// Workflow or pipeline display name.
    pub name: String,
    /// Branch associated with the run.
    pub branch: String,
    /// Git commit SHA tested by this run.
    pub commit_sha: String,
    /// Current execution status.
    pub status: PipelineStatus,
    /// Optional web URL for the pipeline run.
    pub url: Option<String>,
}

/// Kind of shorthand forge reference extracted offline from text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReferenceKind {
    /// `#123` issue or pull request reference.
    IssueOrPr,
    /// `!45` GitLab merge request reference.
    MergeRequest,
}

/// An offline-parsed `#123` or `!45` reference found in commit messages or buffer notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueReference {
    /// Whether this token uses `#` (issue/PR) or `!` (merge request).
    pub kind: ReferenceKind,
    /// Numeric issue/PR/MR identifier.
    pub number: u64,
    /// Exact byte span of the token (including leading `#` or `!`) in the source text.
    pub byte_range: Range<usize>,
    /// Exact matched token text (for example `"#123"` or `"!45"`).
    pub raw: String,
}

/// Extracts `#123` and `!45` forge references offline from commit messages or buffer notes.
///
/// Matches tokens whose prefix (`#` or `!`) is preceded by the start of text, whitespace, or
/// common punctuation (`(`, `[`, `{`, `,`, `;`, `:`, `/`), followed by one or more ASCII digits
/// representing a positive integer (`>= 1`), and not immediately followed by an ASCII letter,
/// digit, or underscore (avoiding hex color literals such as `#123abc`).
#[must_use]
pub fn extract_issue_refs(text: &str) -> Vec<IssueReference> {
    let bytes = text.as_bytes();
    let mut refs = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let kind = match bytes[i] {
            b'#' => ReferenceKind::IssueOrPr,
            b'!' => ReferenceKind::MergeRequest,
            _ => {
                i += 1;
                continue;
            }
        };

        let valid_before = i == 0 || is_valid_ref_preceding_byte(bytes[i - 1]);
        if !valid_before {
            i += 1;
            continue;
        }

        let digits_start = i + 1;
        let mut digits_end = digits_start;
        while digits_end < bytes.len() && bytes[digits_end].is_ascii_digit() {
            digits_end += 1;
        }

        if digits_end == digits_start {
            i += 1;
            continue;
        }

        let valid_after = digits_end == bytes.len()
            || !(bytes[digits_end].is_ascii_alphanumeric() || bytes[digits_end] == b'_');
        if !valid_after {
            i = digits_end;
            continue;
        }

        if let Ok(number) = text[digits_start..digits_end].parse::<u64>()
            && number > 0
        {
            refs.push(IssueReference {
                kind,
                number,
                byte_range: i..digits_end,
                raw: text[i..digits_end].to_owned(),
            });
        }

        i = digits_end;
    }

    refs
}

fn is_valid_ref_preceding_byte(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'(' | b'[' | b'{' | b',' | b';' | b':' | b'/')
}

/// Current schema version for [`PrivateSyncManifest`].
pub const PRIVATE_SYNC_SCHEMA_VERSION: u32 = 1;

/// User-owned Private Git Sync manifest (zero vendor cloud).
///
/// Tracks sanitized settings files and client-side-encrypted `*.note.enc` buffer notes so users
/// can synchronize editor state through their own private Git repository without leaking local
/// home directory usernames or machine-specific absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateSyncManifest {
    /// Manifest format schema version.
    pub schema_version: u32,
    /// Sorted, deduplicated sanitized paths to encrypted `*.note.enc` files.
    pub encrypted_notes: Vec<String>,
    /// Sorted, deduplicated sanitized paths to editor configuration/settings files.
    pub settings_files: Vec<String>,
}

impl Default for PrivateSyncManifest {
    fn default() -> Self {
        Self::new()
    }
}

impl PrivateSyncManifest {
    /// Creates an empty [`PrivateSyncManifest`] at the current schema version.
    #[must_use]
    pub fn new() -> Self {
        Self {
            schema_version: PRIVATE_SYNC_SCHEMA_VERSION,
            encrypted_notes: Vec::new(),
            settings_files: Vec::new(),
        }
    }

    /// Sanitizes and records an encrypted note path if its file name ends with `.note.enc`.
    ///
    /// Returns `true` if the path had the `.note.enc` suffix and was recorded (or already present),
    /// and `false` if the file was rejected for not being an encrypted note.
    pub fn add_encrypted_note(
        &mut self,
        path: &Path,
        home_dir: Option<&Path>,
        workspace_root: Option<&Path>,
    ) -> bool {
        let is_encrypted = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.ends_with(".note.enc"));
        if !is_encrypted {
            return false;
        }
        let sanitized = sanitize_sync_path(path, home_dir, workspace_root);
        if sanitized.is_empty() {
            return false;
        }
        insert_sorted_unique(&mut self.encrypted_notes, sanitized);
        true
    }

    /// Sanitizes and records a settings/configuration file path.
    pub fn add_settings_file(
        &mut self,
        path: &Path,
        home_dir: Option<&Path>,
        workspace_root: Option<&Path>,
    ) {
        let sanitized = sanitize_sync_path(path, home_dir, workspace_root);
        if !sanitized.is_empty() {
            insert_sorted_unique(&mut self.settings_files, sanitized);
        }
    }

    /// Builds a [`PrivateSyncManifest`] from a list of candidate paths, keeping only `*.note.enc`
    /// files in `encrypted_notes` and sanitizing all `$HOME` / `$WORKSPACE_ROOT` prefixes.
    #[must_use]
    pub fn collect_encrypted_notes(
        paths: &[PathBuf],
        home_dir: Option<&Path>,
        workspace_root: Option<&Path>,
    ) -> Self {
        let mut manifest = Self::new();
        for path in paths {
            let _ = manifest.add_encrypted_note(path, home_dir, workspace_root);
        }
        manifest
    }

    /// Serializes the manifest as pretty-printed JSON.
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Deserializes a manifest from JSON.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}

/// Replaces `$WORKSPACE_ROOT` and `$HOME` prefixes in `path` with portable placeholder tokens
/// and normalizes directory separators to `/`.
///
/// When both `workspace_root` and `home_dir` match (for example a workspace located inside the
/// user's home directory), the longer/more specific prefix wins so `$WORKSPACE_ROOT` takes
/// precedence over `$HOME`.
///
/// Rejects paths containing `..` parent traversal segments or NUL bytes by returning an empty
/// string.
#[must_use]
pub fn sanitize_sync_path(
    path: &Path,
    home_dir: Option<&Path>,
    workspace_root: Option<&Path>,
) -> String {
    let norm_path = normalize_slashes(&path.to_string_lossy());
    if norm_path.contains('\0') || norm_path.split('/').any(|seg| seg == "..") {
        return String::new();
    }

    let mut candidates: Vec<(String, &'static str)> = Vec::with_capacity(2);
    if let Some(ws) = workspace_root {
        let norm_ws = normalize_slashes(&ws.to_string_lossy())
            .trim_end_matches('/')
            .to_owned();
        if !norm_ws.is_empty() && !norm_ws.split('/').any(|seg| seg == "..") {
            candidates.push((norm_ws, "$WORKSPACE_ROOT"));
        }
    }
    if let Some(home) = home_dir {
        let norm_home = normalize_slashes(&home.to_string_lossy())
            .trim_end_matches('/')
            .to_owned();
        if !norm_home.is_empty() && !norm_home.split('/').any(|seg| seg == "..") {
            candidates.push((norm_home, "$HOME"));
        }
    }

    // Match the longest prefix first so `$WORKSPACE_ROOT` inside `$HOME` wins.
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    for (prefix, placeholder) in candidates {
        if let Some(suffix) = strip_path_prefix(&norm_path, &prefix) {
            return if suffix.is_empty() {
                placeholder.to_owned()
            } else {
                format!("{placeholder}/{suffix}")
            };
        }
    }

    norm_path
}

fn normalize_slashes(raw: &str) -> String {
    raw.replace('\\', "/")
}

fn strip_path_prefix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        if path.eq_ignore_ascii_case(prefix) {
            return Some("");
        }
        if path.len() > prefix.len()
            && path.is_char_boundary(prefix.len())
            && path[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            return path[prefix.len()..].strip_prefix('/');
        }
        None
    } else {
        if path == prefix {
            return Some("");
        }
        let rest = path.strip_prefix(prefix)?;
        rest.strip_prefix('/')
    }
}

fn insert_sorted_unique(vec: &mut Vec<String>, item: String) {
    if let Err(pos) = vec.binary_search(&item) {
        vec.insert(pos, item);
    }
}
