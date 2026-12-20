//! VS Code Automatic Local History + Atom `git-time-machine` Unified File Timeline.
//!
//! Persists deduplicated automatic and manual snapshots under
//! `<workspace_root>/.ecclesia/local_history/<fnv1a_64_hex>.json`, merges them chronologically
//! with `git log` commit history for the same file, and renders an interactive `860 px × 560 px`
//! NSH File Timeline modal (`test_id = "timeline-modal"`) with source filters, live preview,
//! Split Diff comparison, one-click restore, and local snapshot deletion.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use chrono::Local;
use ecclesia_git::{RESTRICTED_GIT_CONFIG_ARGS, compute_gutter_hunks};
use ecclesia_ui::controls::{
    ButtonVariant, action_button, bar_tooltip, close_action_button, keycap,
};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::{AdaptiveColor, BorderCurve};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};

use crate::mini_animate::{MotionMode, modal_enter_motion};

/// Default cap on persisted local snapshots per file before oldest snapshots are pruned.
pub const DEFAULT_MAX_SNAPSHOTS_PER_FILE: usize = 50;

/// FNV-1a 64-bit offset basis (`0xcbf29ce484222325`).
const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a 64-bit prime (`0x00000100000001b3`).
const FNV1A_64_PRIME: u64 = 0x0000_0100_0000_01b3;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Computes the deterministic 64-bit FNV-1a hash of `bytes`.
#[must_use]
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV1A_64_OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV1A_64_PRIME);
    }
    hash
}

/// Normalizes a file key to forward slashes and trims outer whitespace / leading `./` segments so
/// the resulting FNV-1a filename hash is deterministic across Windows, macOS, and Linux.
#[must_use]
pub fn normalize_file_key(file_key: &str) -> String {
    let replaced = file_key.trim().replace('\\', "/");
    let mut trimmed = replaced.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed.to_owned()
}

/// Persisted snapshot of a single document save inside [`LocalHistoryStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalHistorySnapshot {
    /// Monotonically increasing per-file snapshot identifier.
    pub id: u64,
    /// Unix timestamp (seconds since epoch) when the snapshot was captured.
    pub timestamp_unix: i64,
    /// Human-readable local timestamp (`YYYY-MM-DD HH:MM:SS`).
    pub timestamp_display: String,
    /// Short user or system label (e.g. `"Auto-save"`, `"Manual Checkpoint"`).
    pub label: String,
    /// Deterministic FNV-1a 64-bit hash of [`Self::content`] used for fast deduplication.
    pub content_hash: u64,
    /// Total number of logical lines in [`Self::content`].
    pub line_count: usize,
    /// UTF-8 byte length of [`Self::content`].
    pub byte_len: usize,
    /// Number of lines added relative to the immediately preceding snapshot.
    pub lines_added: usize,
    /// Number of lines removed relative to the immediately preceding snapshot.
    pub lines_removed: usize,
    /// Full UTF-8 text content captured at this point in time.
    pub content: String,
}

/// Origin of an entry in the unified file timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimelineSource {
    /// Automatically or manually captured local save snapshot on disk.
    LocalSave,
    /// Historical Git commit affecting the file.
    GitCommit,
}

impl TimelineSource {
    /// Short badge label shown alongside each timeline row.
    #[must_use]
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::LocalSave => "Local",
            Self::GitCommit => "Git",
        }
    }

    /// Filter-pill display label shown in the modal header.
    #[must_use]
    pub const fn filter_label(self) -> &'static str {
        match self {
            Self::LocalSave => "Local Saves",
            Self::GitCommit => "Git Commits",
        }
    }
}

/// Unified chronological entry representing either a [`LocalHistorySnapshot`] or a Git commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    /// Stable unique identifier used as the NSH list reconciliation key.
    pub id: String,
    /// Whether this entry came from local save history or Git commit history.
    pub source: TimelineSource,
    /// Unix timestamp (seconds since epoch) used for newest-first sorting.
    pub timestamp_unix: i64,
    /// Human-readable timestamp string rendered in the timeline list and preview header.
    pub timestamp_display: String,
    /// Primary display title (snapshot label or commit subject).
    pub title: String,
    /// Secondary metadata line (line-delta summary or abbreviated SHA + author).
    pub subtitle: String,
    /// Snapshot ID when [`Self::source`] is [`TimelineSource::LocalSave`].
    pub snapshot_id: Option<u64>,
    /// Full Git commit SHA when [`Self::source`] is [`TimelineSource::GitCommit`].
    pub commit_hash: Option<String>,
}

/// On-disk JSON envelope stored per hashed file key inside `.ecclesia/local_history/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedFileHistory {
    version: u32,
    file_key: String,
    snapshots: Vec<LocalHistorySnapshot>,
}

/// Workspace-scoped persistent store for automatic and manual local save snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalHistoryStore {
    root_dir: PathBuf,
    max_snapshots_per_file: usize,
}

impl LocalHistoryStore {
    /// Creates a store rooted at `<workspace_root>/.ecclesia/local_history` with a default cap of
    /// `50` snapshots per file.
    #[must_use]
    pub fn new(workspace_root: &Path) -> Self {
        Self::with_max_snapshots(workspace_root, DEFAULT_MAX_SNAPSHOTS_PER_FILE)
    }

    /// Creates a store rooted at `<workspace_root>/.ecclesia/local_history` with a custom per-file
    /// snapshot retention limit (clamped to at least `1`).
    #[must_use]
    pub fn with_max_snapshots(workspace_root: &Path, max_snapshots_per_file: usize) -> Self {
        Self {
            root_dir: workspace_root.join(".ecclesia").join("local_history"),
            max_snapshots_per_file: max_snapshots_per_file.max(1),
        }
    }

    /// Returns the directory containing per-file local history JSON files.
    #[must_use]
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns the deterministic filesystem-safe JSON storage path for `file_key`.
    #[must_use]
    pub fn history_file_path(&self, file_key: &str) -> PathBuf {
        let normalized = normalize_file_key(file_key);
        let hash = fnv1a_64(normalized.as_bytes());
        self.root_dir.join(format!("{hash:016x}.json"))
    }

    /// Records a new snapshot for `file_key` if `content` differs from the most recent snapshot.
    ///
    /// Returns `Ok(None)` without rewriting disk when `content` has the exact same FNV-1a hash and
    /// text as the latest saved snapshot. Otherwise computes the Histogram line delta against the
    /// previous snapshot, prepends the new snapshot (newest-first), truncates to the retention cap,
    /// and writes atomically via a `.tmp` file + rename.
    pub fn record_snapshot(
        &self,
        file_key: &str,
        label: &str,
        content: &str,
    ) -> Result<Option<LocalHistorySnapshot>, String> {
        let mut snapshots = self.list_snapshots(file_key);
        let content_hash = fnv1a_64(content.as_bytes());

        if let Some(latest) = snapshots.first()
            && latest.content_hash == content_hash
            && latest.content == content
        {
            return Ok(None);
        }

        let line_count = count_lines(content);
        let (lines_added, lines_removed) = match snapshots.first() {
            Some(prev) => compute_line_delta(&prev.content, content),
            None => (line_count, 0),
        };

        let next_id = snapshots
            .iter()
            .map(|snap| snap.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);

        let now = Local::now();
        let trimmed_label = label.trim();
        let resolved_label = if trimmed_label.is_empty() {
            "Auto-save".to_owned()
        } else {
            trimmed_label.to_owned()
        };

        let snapshot = LocalHistorySnapshot {
            id: next_id,
            timestamp_unix: now.timestamp(),
            timestamp_display: now.format("%Y-%m-%d %H:%M:%S").to_string(),
            label: resolved_label,
            content_hash,
            line_count,
            byte_len: content.len(),
            lines_added,
            lines_removed,
            content: content.to_owned(),
        };

        snapshots.insert(0, snapshot.clone());
        snapshots.truncate(self.max_snapshots_per_file);

        self.write_snapshots(file_key, &snapshots)?;
        Ok(Some(snapshot))
    }

    /// Lists all persisted snapshots for `file_key`, ordered newest-first.
    #[must_use]
    pub fn list_snapshots(&self, file_key: &str) -> Vec<LocalHistorySnapshot> {
        let path = self.history_file_path(file_key);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        if let Ok(envelope) = serde_json::from_str::<PersistedFileHistory>(&raw) {
            return envelope.snapshots;
        }
        serde_json::from_str::<Vec<LocalHistorySnapshot>>(&raw).unwrap_or_default()
    }

    /// Looks up a specific persisted snapshot by `snapshot_id` for `file_key`.
    #[must_use]
    pub fn get_snapshot(&self, file_key: &str, snapshot_id: u64) -> Option<LocalHistorySnapshot> {
        self.list_snapshots(file_key)
            .into_iter()
            .find(|snap| snap.id == snapshot_id)
    }

    /// Deletes a single snapshot by `snapshot_id` for `file_key`.
    ///
    /// Returns `Ok(true)` if a matching snapshot was removed, or `Ok(false)` if no such snapshot
    /// existed.
    pub fn delete_snapshot(&self, file_key: &str, snapshot_id: u64) -> Result<bool, String> {
        let mut snapshots = self.list_snapshots(file_key);
        let original_len = snapshots.len();
        snapshots.retain(|snap| snap.id != snapshot_id);
        if snapshots.len() == original_len {
            return Ok(false);
        }
        if snapshots.is_empty() {
            self.clear_file_history(file_key)?;
        } else {
            self.write_snapshots(file_key, &snapshots)?;
        }
        Ok(true)
    }

    /// Removes all persisted local history for `file_key`.
    pub fn clear_file_history(&self, file_key: &str) -> Result<(), String> {
        let path = self.history_file_path(file_key);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!(
                "failed to clear local history file {}: {err}",
                path.display()
            )),
        }
    }

    /// Atomically persists `snapshots` for `file_key` via a `.tmp` file + rename.
    fn write_snapshots(
        &self,
        file_key: &str,
        snapshots: &[LocalHistorySnapshot],
    ) -> Result<(), String> {
        fs::create_dir_all(&self.root_dir).map_err(|err| {
            format!(
                "failed to create local history directory {}: {err}",
                self.root_dir.display()
            )
        })?;

        let path = self.history_file_path(file_key);
        let envelope = PersistedFileHistory {
            version: 1,
            file_key: normalize_file_key(file_key),
            snapshots: snapshots.to_vec(),
        };
        let json = serde_json::to_string_pretty(&envelope)
            .map_err(|err| format!("failed to serialize local history: {err}"))?;

        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json).map_err(|err| {
            format!(
                "failed to write temporary local history file {}: {err}",
                tmp_path.display()
            )
        })?;

        if let Err(err) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "failed to commit local history file {}: {err}",
                path.display()
            ));
        }

        Ok(())
    }
}

/// Counts logical lines in `text` (empty string has `0` lines).
#[must_use]
fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.lines().count()
    }
}

/// Computes `(lines_added, lines_removed)` between `before` and `after` using Histogram diffing.
#[must_use]
fn compute_line_delta(before: &str, after: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for hunk in compute_gutter_hunks(before, after) {
        added = added.saturating_add(hunk.after_len() as usize);
        removed = removed.saturating_add(hunk.before_len() as usize);
    }
    (added, removed)
}

/// Resolves `file_path` to a forward-slash relative path inside `workspace_root`, rejecting
/// traversal outside the repository root.
#[must_use]
fn relative_posix_path(workspace_root: &Path, file_path: &Path) -> Option<String> {
    let rel_buf: PathBuf = if let Ok(stripped) = file_path.strip_prefix(workspace_root) {
        stripped.to_path_buf()
    } else if file_path.is_absolute() {
        let canon_root = fs::canonicalize(workspace_root).ok()?;
        let canon_file = fs::canonicalize(file_path).ok()?;
        canon_file.strip_prefix(&canon_root).ok()?.to_path_buf()
    } else {
        file_path.to_path_buf()
    };

    let mut segments = Vec::new();
    for component in rel_buf.components() {
        match component {
            Component::Normal(part) => segments.push(part.to_str()?),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

/// Configures a non-interactive, windowless (on Windows) read-only `git` command.
fn silent_git_command(workspace_root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(workspace_root)
        .args(RESTRICTED_GIT_CONFIG_ARGS)
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Loads up to `limit` historical Git commits touching `file_path` inside `workspace_root`.
///
/// Returns an empty `Vec` if `workspace_root` is not a Git repository, `file_path` escapes the
/// workspace, `limit == 0`, or `git` is unavailable.
#[must_use]
pub fn load_git_file_commits(
    workspace_root: &Path,
    file_path: &Path,
    limit: usize,
) -> Vec<TimelineEntry> {
    if limit == 0 {
        return Vec::new();
    }
    let Some(rel_path) = relative_posix_path(workspace_root, file_path) else {
        return Vec::new();
    };

    let limit_arg = limit.to_string();
    let output = silent_git_command(workspace_root)
        .args([
            "log",
            "-n",
            &limit_arg,
            "--format=%H%x1f%ct%x1f%ci%x1f%an%x1f%s",
            "--",
            &rel_path,
        ])
        .output();

    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_git_log_entries(&stdout)
}

/// Parses unit-separator-delimited `git log` lines into [`TimelineEntry`] values.
#[must_use]
fn parse_git_log_entries(stdout: &str) -> Vec<TimelineEntry> {
    let mut entries = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut fields = line.splitn(5, '\x1f');
        let (Some(hash), Some(ts_str), Some(iso_date), Some(author), Some(subject)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        let hash = hash.trim();
        if !is_valid_commit_hash(hash) {
            continue;
        }
        let timestamp_unix = ts_str.trim().parse::<i64>().unwrap_or(0);
        let timestamp_display = iso_date.trim().chars().take(19).collect::<String>();
        let short_hash: String = hash.chars().take(7).collect();
        let subject_trimmed = subject.trim();
        let title = if subject_trimmed.is_empty() {
            format!("Commit {short_hash}")
        } else {
            subject_trimmed.to_owned()
        };
        let author_trimmed = author.trim();
        let subtitle = if author_trimmed.is_empty() {
            short_hash
        } else {
            format!("{short_hash} | {author_trimmed}")
        };

        entries.push(TimelineEntry {
            id: format!("git:{hash}"),
            source: TimelineSource::GitCommit,
            timestamp_unix,
            timestamp_display,
            title,
            subtitle,
            snapshot_id: None,
            commit_hash: Some(hash.to_owned()),
        });
    }
    entries
}

/// Returns `true` when `commit_hash` is a safe ASCII hexadecimal Git object prefix (`4..=40` chars).
#[must_use]
fn is_valid_commit_hash(commit_hash: &str) -> bool {
    (4..=40).contains(&commit_hash.len()) && commit_hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Loads the historical contents of `file_path` at `commit_hash` via `git show <hash>:<rel_posix>`.
///
/// Validates that `commit_hash` is `4..=40` ASCII hex characters and that `file_path` resolves
/// cleanly inside `workspace_root` before invoking `git`.
#[must_use]
pub fn load_git_file_at_commit(
    workspace_root: &Path,
    file_path: &Path,
    commit_hash: &str,
) -> Option<String> {
    let trimmed = commit_hash.trim();
    if !is_valid_commit_hash(trimmed) {
        return None;
    }
    let rel_posix = relative_posix_path(workspace_root, file_path)?;
    let spec = format!("{trimmed}:{rel_posix}");

    let output = silent_git_command(workspace_root)
        .args(["show", &spec])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Merges local save snapshots and Git commit entries into a single newest-first timeline.
#[must_use]
pub fn build_unified_timeline(
    local: &[LocalHistorySnapshot],
    git_commits: &[TimelineEntry],
) -> Vec<TimelineEntry> {
    let mut merged = Vec::with_capacity(local.len() + git_commits.len());

    for snap in local {
        let line_noun = if snap.line_count == 1 {
            "line"
        } else {
            "lines"
        };
        merged.push(TimelineEntry {
            id: format!("local:{}", snap.id),
            source: TimelineSource::LocalSave,
            timestamp_unix: snap.timestamp_unix,
            timestamp_display: snap.timestamp_display.clone(),
            title: snap.label.clone(),
            subtitle: format!(
                "+{} / -{} | {} {line_noun}",
                snap.lines_added, snap.lines_removed, snap.line_count
            ),
            snapshot_id: Some(snap.id),
            commit_hash: None,
        });
    }

    merged.extend(git_commits.iter().cloned());

    merged.sort_by(|a, b| {
        b.timestamp_unix
            .cmp(&a.timestamp_unix)
            .then_with(|| match (a.source, b.source) {
                (TimelineSource::LocalSave, TimelineSource::GitCommit) => Ordering::Less,
                (TimelineSource::GitCommit, TimelineSource::LocalSave) => Ordering::Greater,
                _ => Ordering::Equal,
            })
            .then_with(|| b.snapshot_id.cmp(&a.snapshot_id))
            .then_with(|| b.id.cmp(&a.id))
    });

    merged
}

/// Reactive view-model state backing [`timeline_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineModalState {
    /// Whether the File Timeline modal is currently open.
    pub open: bool,
    /// Human-readable file name or relative path shown in the modal header.
    pub file_label: String,
    /// Normalized file key used to query [`LocalHistoryStore`].
    pub file_key: String,
    /// Unified list of local save snapshots and Git commits (newest-first).
    pub entries: Vec<TimelineEntry>,
    /// Selected index into [`Self::entries`].
    pub selected_idx: usize,
    /// Preview text excerpt rendered in the right-hand monospace code viewer.
    pub preview_excerpt: String,
    /// Optional source filter (`None` = All, `Some(LocalSave)`, `Some(GitCommit)`).
    pub filter_source: Option<TimelineSource>,
}

impl TimelineModalState {
    /// Returns `(original_index, &TimelineEntry)` pairs matching [`Self::filter_source`].
    #[must_use]
    pub fn filtered_entries(&self) -> Vec<(usize, &TimelineEntry)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.filter_source.is_none_or(|src| entry.source == src))
            .collect()
    }

    /// Returns the currently selected entry if it exists and matches [`Self::filter_source`],
    /// falling back to the first visible filtered entry.
    #[must_use]
    pub fn selected_entry(&self) -> Option<&TimelineEntry> {
        if let Some(entry) = self.entries.get(self.selected_idx)
            && self.filter_source.is_none_or(|src| entry.source == src)
        {
            return Some(entry);
        }
        self.filtered_entries().first().map(|(_, entry)| *entry)
    }

    /// Counts `(local_count, git_count)` across all entries in [`Self::entries`].
    #[must_use]
    pub fn source_counts(&self) -> (usize, usize) {
        let mut local = 0usize;
        let mut git = 0usize;
        for entry in &self.entries {
            match entry.source {
                TimelineSource::LocalSave => local += 1,
                TimelineSource::GitCommit => git += 1,
            }
        }
        (local, git)
    }
}

/// User actions emitted by [`timeline_modal_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineAction {
    /// Highlight and load preview for the entry at the given index into [`TimelineModalState::entries`].
    SelectEntry(usize),
    /// Change the active timeline source filter (`None` = All).
    SetFilter(Option<TimelineSource>),
    /// Immediately capture a manual checkpoint snapshot of the active document.
    SaveCheckpointNow,
    /// Open the selected timeline entry against the live buffer in Split Diff view.
    CompareSelectedInSplitDiff,
    /// Restore the active buffer to the selected timeline entry's full contents.
    RestoreSelected,
    /// Delete a persisted local snapshot by ID.
    DeleteLocalSnapshot(u64),
    /// Dismiss the File Timeline modal.
    Close,
}

/// Renders the interactive `860 px × 560 px` Unified File Timeline modal (`test_id = "timeline-modal"`).
///
/// Includes filter pills (`All`, `Local Saves`, `Git Commits`), a `Save Checkpoint` button,
/// a left chronological list with `Local` / `Git` badges, and a right live code preview pane with
/// **Compare in Split Diff**, **Restore This Version**, and **Delete** (for local saves).
pub(crate) fn timeline_modal_view(
    state: Signal<TimelineModalState>,
    on_action: impl Fn(TimelineAction) + Copy + 'static,
) -> impl IntoElement {
    when(
        move || state.with(|s| s.open),
        move || {
            let nav_opts = KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                repeat: true,
                pass_through: false,
                for_focus: false,
                over_focused: OverFocused::Always,
            };
            let single_opts = KeyOptions {
                repeat: false,
                ..nav_opts
            };

            on_key_with("escape", single_opts, move |_| {
                on_action(TimelineAction::Close);
            });
            on_key_with("down", nav_opts, move |_| {
                if let Some(next_idx) = state.with_untracked(|s| step_filtered_selection(s, true)) {
                    on_action(TimelineAction::SelectEntry(next_idx));
                }
            });
            on_key_with("up", nav_opts, move |_| {
                if let Some(prev_idx) = state.with_untracked(|s| step_filtered_selection(s, false))
                {
                    on_action(TimelineAction::SelectEntry(prev_idx));
                }
            });

            let modal_motion =
                modal_enter_motion(MotionMode::resolve(true, false, reduce_motion()));

            view()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0()
                .items_center()
                .justify_center()
                .bg(hsla(0.0, 0.0, 0.0, 0.36))
                .child(
                    button()
                        .accessibility_label("Dismiss File Timeline")
                        .on_press(move || on_action(TimelineAction::Close))
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .right_0(),
                )
                .child(
                    view()
                        .bind_motion(&modal_motion)
                        .test_id("timeline-modal")
                        .w(px(860.0))
                        .h(px(560.0))
                        .rounded(px(12.0))
                        .bg(move || theme().popover)
                        .border_1()
                        .border_color(move || theme().border)
                        .shadow_lg()
                        .flex_col()
                        .overflow_hidden()
                        // 1. Header Bar: Title + File Badge + Filter Pills + Save Checkpoint + Close
                        .child(timeline_header_bar(state, on_action))
                        // 2. Split Body: Left Chronological List + Right Code Preview Pane
                        .child(
                            view()
                                .flex_row()
                                .flex_1()
                                .min_h(px(0.0))
                                .overflow_hidden()
                                .child(timeline_entries_column(state, on_action))
                                .child(timeline_preview_column(state, on_action)),
                        )
                        // 3. Footer Hint & Summary Strip
                        .child(timeline_footer_bar(state)),
                )
        },
    )
}

/// Computes the next or previous original entry index within the currently filtered timeline view.
#[must_use]
fn step_filtered_selection(state: &TimelineModalState, forward: bool) -> Option<usize> {
    let filtered = state.filtered_entries();
    if filtered.is_empty() {
        return None;
    }
    let pos = filtered
        .iter()
        .position(|(orig_idx, _)| *orig_idx == state.selected_idx);
    let target_pos = match pos {
        Some(idx) if forward => (idx + 1) % filtered.len(),
        Some(idx) => idx.checked_sub(1).unwrap_or(filtered.len() - 1),
        None => 0,
    };
    filtered.get(target_pos).map(|(orig_idx, _)| *orig_idx)
}

/// Renders the modal top header with title, active file badge, filter pills, and checkpoint button.
fn timeline_header_bar(
    state: Signal<TimelineModalState>,
    on_action: impl Fn(TimelineAction) + Copy + 'static,
) -> impl IntoElement {
    view()
        .px(px(14.0))
        .py(px(10.0))
        .flex_row()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .child(icon_view(Icon::Clock, 15.0))
        .child(
            text("File Timeline")
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().popover_foreground),
        )
        .child(
            view()
                .min_w(px(0.0))
                .max_w(px(180.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(move || theme().radius * 0.5)
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().muted)
                .overflow_hidden()
                .child(
                    text(move || {
                        state.with(|s| {
                            if s.file_label.is_empty() {
                                "Untitled".to_owned()
                            } else {
                                s.file_label.clone()
                            }
                        })
                    })
                    .text_xs()
                    .number_of_lines(1)
                    .text_color(move || theme().muted_foreground),
                ),
        )
        .child(view().w(px(6.0)))
        .child(timeline_filter_pill("All", None, state, on_action))
        .child(timeline_filter_pill(
            TimelineSource::LocalSave.filter_label(),
            Some(TimelineSource::LocalSave),
            state,
            on_action,
        ))
        .child(timeline_filter_pill(
            TimelineSource::GitCommit.filter_label(),
            Some(TimelineSource::GitCommit),
            state,
            on_action,
        ))
        .child(view().flex_1())
        .child(action_button(
            "Save Checkpoint",
            ButtonVariant::Secondary,
            move || on_action(TimelineAction::SaveCheckpointNow),
        ))
        .child(close_action_button(
            "Close",
            "Close File Timeline (Esc)",
            move || on_action(TimelineAction::Close),
        ))
}

/// Renders one clickable filter pill (`All`, `Local Saves`, or `Git Commits`).
fn timeline_filter_pill(
    label: &'static str,
    target: Option<TimelineSource>,
    state: Signal<TimelineModalState>,
    on_action: impl Fn(TimelineAction) + Copy + 'static,
) -> impl IntoElement {
    let hovered = signal(false);
    let is_active = move || state.with(|s| s.filter_source == target);
    button()
        .accessibility_label(format!("Filter timeline: {label}"))
        .tooltip(bar_tooltip(format!("Filter timeline: {label}")))
        .cursor(Cursor::Pointer)
        .selected(is_active)
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .on_press(move || on_action(TimelineAction::SetFilter(target)))
        .h(px(26.0))
        .px(px(9.0))
        .rounded(move || theme().radius * 0.7)
        .border_1()
        .border_color(move || {
            if is_active() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if is_active() {
                theme().primary
            } else {
                theme().secondary
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if is_active() {
                    theme().primary.opacity(0.88)
                } else {
                    theme().accent
                }
            })
        })
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .items_center()
        .justify_center()
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if is_active() {
                        theme().primary_foreground
                    } else if hovered.get() {
                        theme().accent_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
}

/// Renders the left chronological list (`330 px`) with source badges (`Local` / `Git`).
fn timeline_entries_column(
    state: Signal<TimelineModalState>,
    on_action: impl Fn(TimelineAction) + Copy + 'static,
) -> impl IntoElement {
    scroll()
        .smooth_wheel(true)
        .w(px(330.0))
        .h_full()
        .flex_shrink(0.0)
        .border_r_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_col()
                .p_2()
                .gap_1()
                .child(when(
                    move || state.with(|s| s.filtered_entries().is_empty()),
                    move || {
                        view().p_3().child(
                            text(move || {
                                state.with(|s| match s.filter_source {
                                    None => {
                                        "No local saves or Git commits recorded for this file yet."
                                    }
                                    Some(TimelineSource::LocalSave) => {
                                        "No local snapshots yet. Save or click Save Checkpoint."
                                    }
                                    Some(TimelineSource::GitCommit) => {
                                        "No Git commits found for this file in the workspace."
                                    }
                                })
                            })
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        )
                    },
                ))
                .child(each(
                    move || {
                        state.with(|s| {
                            s.filtered_entries()
                                .into_iter()
                                .map(|(idx, entry)| (idx, entry.clone()))
                                .collect::<Vec<(usize, TimelineEntry)>>()
                        })
                    },
                    |(idx, entry)| format!("{idx}:{}:{}", entry.id, entry.timestamp_unix),
                    move |row_sig, _| {
                        let (orig_idx, entry) = row_sig.get_untracked();
                        let source = entry.source;
                        let title = entry.title;
                        let timestamp = entry.timestamp_display;
                        let subtitle = entry.subtitle;
                        let row_a11y =
                            format!("Select {} {} at {}", source.badge_label(), title, timestamp);

                        button()
                            .accessibility_label(row_a11y)
                            .cursor(Cursor::Pointer)
                            .selected(move || state.with(|s| s.selected_idx == orig_idx))
                            .on_press(move || on_action(TimelineAction::SelectEntry(orig_idx)))
                            .w_full()
                            .px(px(8.0))
                            .py(px(7.0))
                            .rounded(px(7.0))
                            .border_1()
                            .border_color(move || {
                                if state.with(|s| s.selected_idx == orig_idx) {
                                    theme().primary
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .flex_col()
                            .items_start()
                            .gap(px(3.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .selected_style(|s| s.bg(move || theme().secondary))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(timeline_source_badge(source))
                                    .child(
                                        view().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                            text(title)
                                                .text_xs()
                                                .number_of_lines(1)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().popover_foreground),
                                        ),
                                    ),
                            )
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        text(timestamp)
                                            .flex_shrink(0.0)
                                            .text_xs()
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(view().flex_1())
                                    .child(
                                        view()
                                            .min_w(px(0.0))
                                            .flex_shrink(1.0)
                                            .overflow_hidden()
                                            .child(
                                                text(subtitle)
                                                    .text_xs()
                                                    .number_of_lines(1)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    ),
                            )
                    },
                )),
        )
}

/// Renders the colored `Local` or `Git` source pill badge for a timeline row.
fn timeline_source_badge(source: TimelineSource) -> impl IntoElement {
    let semantic_fg = move || {
        let t = theme();
        match source {
            TimelineSource::LocalSave => t.color("success").unwrap_or(t.primary),
            TimelineSource::GitCommit => t.color("info").unwrap_or(t.primary),
        }
    };

    view()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(move || semantic_fg().opacity(0.16))
        .flex_shrink(0.0)
        .child(
            text(source.badge_label())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(semantic_fg),
        )
}

/// Renders the right-hand live code preview pane with Compare, Restore, and Delete actions.
fn timeline_preview_column(
    state: Signal<TimelineModalState>,
    on_action: impl Fn(TimelineAction) + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .flex_col()
        .bg(move || theme().background)
        // Action Toolbar for the Selected Snapshot / Commit
        .child(
            view()
                .px(px(12.0))
                .py(px(8.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().card)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            text(move || {
                                state.with(|s| {
                                    s.selected_entry()
                                        .map_or_else(|| "No version selected".to_owned(), |e| e.title.clone())
                                })
                            })
                            .text_xs()
                            .number_of_lines(1)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                        )
                        .child(
                            text(move || {
                                state.with(|s| {
                                    s.selected_entry().map_or_else(String::new, |e| {
                                        format!(
                                            "{} | {} | {}",
                                            e.source.badge_label(),
                                            e.timestamp_display,
                                            e.subtitle
                                        )
                                    })
                                })
                            })
                            .text_xs()
                            .number_of_lines(1)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(when(
                    move || state.with(|s| s.selected_entry().is_some()),
                    move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(action_button(
                                "Compare in Split Diff",
                                ButtonVariant::Secondary,
                                move || on_action(TimelineAction::CompareSelectedInSplitDiff),
                            ))
                            .child(action_button(
                                "Restore This Version",
                                ButtonVariant::Primary,
                                move || on_action(TimelineAction::RestoreSelected),
                            ))
                            .child(when(
                                move || {
                                    state.with(|s| {
                                        s.selected_entry().is_some_and(|e| {
                                            e.source == TimelineSource::LocalSave
                                                && e.snapshot_id.is_some()
                                        })
                                    })
                                },
                                move || {
                                    let del_hovered = signal(false);
                                    let del_fg = move || {
                                        if del_hovered.get() {
                                            let t = theme();
                                            t.color("destructive-foreground")
                                                .unwrap_or(t.primary_foreground)
                                        } else {
                                            theme().secondary_foreground
                                        }
                                    };
                                    button()
                                        .accessibility_label("Delete Local Snapshot")
                                        .tooltip(bar_tooltip("Delete local snapshot"))
                                        .cursor(Cursor::Pointer)
                                        .on_mouse_enter(move |_: &MouseEvent| {
                                            del_hovered.set(true);
                                        })
                                        .on_mouse_leave(move |_: &MouseEvent| {
                                            del_hovered.set(false);
                                        })
                                        .on_press(move || {
                                            let snap_id = state.with_untracked(|s| {
                                                s.selected_entry().and_then(|e| {
                                                    (e.source == TimelineSource::LocalSave)
                                                        .then_some(e.snapshot_id)
                                                        .flatten()
                                                })
                                            });
                                            if let Some(id) = snap_id {
                                                on_action(TimelineAction::DeleteLocalSnapshot(id));
                                            }
                                        })
                                        .h(px(28.0))
                                        .px(px(9.0))
                                        .flex_shrink(0.0)
                                        .rounded(move || theme().radius * 0.75)
                                        .border_1()
                                        .border_color(move || {
                                            if del_hovered.get() {
                                                theme().destructive
                                            } else {
                                                theme().border
                                            }
                                        })
                                        .bg(move || theme().secondary)
                                        .hover(|s| s.bg(move || theme().destructive))
                                        .active(|s| s.opacity(0.84))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(icon_view_tinted(Icon::Trash, 12.0, del_fg))
                                        .child(
                                            text("Delete")
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(del_fg),
                                        )
                                },
                            ))
                    },
                )),
        )
        // Scrollable Monospace Code Preview
        .child(
            scroll()
                .smooth_wheel(true)
                .flex_1()
                .min_h(px(0.0))
                .child(
                    view().p(px(12.0)).flex_col().child(
                        text(move || {
                            state.with(|s| {
                                if s.preview_excerpt.is_empty() {
                                    "Select a local save or Git commit on the left to inspect its contents."
                                        .to_owned()
                                } else {
                                    s.preview_excerpt.clone()
                                }
                            })
                        })
                        .text_xs()
                        .font_family(DEFAULT_CODE_FONT_STACK)
                        .text_color(move || theme().foreground),
                    ),
                ),
        )
}

/// Renders the footer shortcut hints and entry counters.
fn timeline_footer_bar(state: Signal<TimelineModalState>) -> impl IntoElement {
    view()
        .px(px(14.0))
        .py(px(6.0))
        .flex_row()
        .items_center()
        .gap_2()
        .border_t_1()
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .child(keycap("↑/↓"))
        .child(
            text("Navigate")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(keycap("Esc"))
        .child(
            text("Close")
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(move || {
                state.with(|s| {
                    let (local, git) = s.source_counts();
                    format!("{local} local saves | {git} git commits")
                })
            })
            .text_xs()
            .text_color(move || theme().muted_foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_workspace(name: &str) -> PathBuf {
        let seq = TEST_DIR_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_local_history_{name}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp workspace");
        dir
    }

    #[test]
    fn fnv1a_and_key_normalization_are_deterministic_and_cross_platform() {
        let win = normalize_file_key(r"  .\crates\ecclesia-shell\src\lib.rs  ");
        let posix = normalize_file_key("crates/ecclesia-shell/src/lib.rs");
        assert_eq!(win, posix);
        assert_eq!(fnv1a_64(win.as_bytes()), fnv1a_64(posix.as_bytes()));
        assert_ne!(fnv1a_64(b"a.rs"), fnv1a_64(b"b.rs"));
    }

    #[test]
    fn deduplication_skips_identical_consecutive_saves() {
        let ws = temp_workspace("dedup");
        let store = LocalHistoryStore::new(&ws);

        let first = store
            .record_snapshot("src/main.rs", "Auto-save", "fn main() {}\n")
            .expect("first snapshot")
            .expect("first snapshot should be stored");
        assert_eq!(first.id, 1);
        assert_eq!(first.line_count, 1);
        assert_eq!(first.lines_added, 1);
        assert_eq!(first.lines_removed, 0);

        // Identical save produces Ok(None) and zero extra entries.
        let dup = store
            .record_snapshot("src/main.rs", "Auto-save", "fn main() {}\n")
            .expect("dedup save");
        assert!(dup.is_none());
        assert_eq!(store.list_snapshots("src/main.rs").len(), 1);

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn line_delta_calculation_tracks_insertions_and_removals() {
        let ws = temp_workspace("delta");
        let store = LocalHistoryStore::new(&ws);

        let v1 = "alpha\nbeta\ngamma\n";
        let v2 = "alpha\nbeta_edited\ngamma\ndelta\nepsilon\n";

        let s1 = store
            .record_snapshot("notes.md", "Save 1", v1)
            .expect("s1")
            .expect("s1 created");
        assert_eq!(s1.lines_added, 3);
        assert_eq!(s1.lines_removed, 0);

        let s2 = store
            .record_snapshot("notes.md", "Save 2", v2)
            .expect("s2")
            .expect("s2 created");
        // 1 line modified (`beta` -> `beta_edited`) + 2 lines added (`delta`, `epsilon`) => +3 / -1.
        assert_eq!(s2.lines_added, 3);
        assert_eq!(s2.lines_removed, 1);
        assert_eq!(s2.line_count, 5);
        assert_eq!(s2.byte_len, v2.len());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn persistence_round_trip_and_get_snapshot() {
        let ws = temp_workspace("roundtrip");
        let store = LocalHistoryStore::new(&ws);

        let s1 = store
            .record_snapshot("paper.typ", "Draft 1", "= Intro\nHello\n")
            .expect("s1")
            .expect("created");
        let s2 = store
            .record_snapshot("paper.typ", "Checkpoint", "= Intro\nHello world\n")
            .expect("s2")
            .expect("created");

        // Fresh store instance reading from disk sees newest-first order.
        let reopened = LocalHistoryStore::new(&ws);
        let listed = reopened.list_snapshots("paper.typ");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, s2.id);
        assert_eq!(listed[1].id, s1.id);
        assert_eq!(listed[0].label, "Checkpoint");

        let fetched = reopened
            .get_snapshot("paper.typ", s1.id)
            .expect("should find first snapshot by id");
        assert_eq!(fetched.content, "= Intro\nHello\n");
        assert!(reopened.get_snapshot("paper.typ", 9999).is_none());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn max_cap_prunes_oldest_snapshots() {
        let ws = temp_workspace("cap");
        let store = LocalHistoryStore::with_max_snapshots(&ws, 3);

        for i in 1..=5 {
            store
                .record_snapshot("doc.txt", &format!("v{i}"), &format!("version {i}\n"))
                .expect("record")
                .expect("created");
        }

        let listed = store.list_snapshots("doc.txt");
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].label, "v5");
        assert_eq!(listed[1].label, "v4");
        assert_eq!(listed[2].label, "v3");

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn delete_snapshot_and_clear_file_history() {
        let ws = temp_workspace("delete");
        let store = LocalHistoryStore::new(&ws);

        let s1 = store
            .record_snapshot("a.rs", "One", "1\n")
            .expect("s1")
            .expect("created");
        let s2 = store
            .record_snapshot("a.rs", "Two", "2\n")
            .expect("s2")
            .expect("created");

        assert!(!store.delete_snapshot("a.rs", 999).expect("missing id"));
        assert!(store.delete_snapshot("a.rs", s1.id).expect("delete s1"));

        let remaining = store.list_snapshots("a.rs");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, s2.id);

        store.clear_file_history("a.rs").expect("clear");
        assert!(store.list_snapshots("a.rs").is_empty());
        assert!(!store.history_file_path("a.rs").exists());

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn unified_timeline_merges_and_sorts_chronologically_newest_first() {
        let local = vec![
            LocalHistorySnapshot {
                id: 2,
                timestamp_unix: 1_700_000_300,
                timestamp_display: "2023-11-14 22:18:20".to_owned(),
                label: "Manual Checkpoint".to_owned(),
                content_hash: 22,
                line_count: 10,
                byte_len: 120,
                lines_added: 2,
                lines_removed: 1,
                content: "v2".to_owned(),
            },
            LocalHistorySnapshot {
                id: 1,
                timestamp_unix: 1_700_000_100,
                timestamp_display: "2023-11-14 22:15:00".to_owned(),
                label: "Auto-save".to_owned(),
                content_hash: 11,
                line_count: 9,
                byte_len: 100,
                lines_added: 9,
                lines_removed: 0,
                content: "v1".to_owned(),
            },
        ];

        let git = vec![
            TimelineEntry {
                id: "git:abcdef123456".to_owned(),
                source: TimelineSource::GitCommit,
                timestamp_unix: 1_700_000_400,
                timestamp_display: "2023-11-14 22:20:00".to_owned(),
                title: "feat: newest commit".to_owned(),
                subtitle: "abcdef1 | Alice".to_owned(),
                snapshot_id: None,
                commit_hash: Some("abcdef123456".to_owned()),
            },
            TimelineEntry {
                id: "git:123456abcdef".to_owned(),
                source: TimelineSource::GitCommit,
                timestamp_unix: 1_700_000_200,
                timestamp_display: "2023-11-14 22:16:40".to_owned(),
                title: "fix: middle commit".to_owned(),
                subtitle: "123456a | Bob".to_owned(),
                snapshot_id: None,
                commit_hash: Some("123456abcdef".to_owned()),
            },
        ];

        let timeline = build_unified_timeline(&local, &git);
        assert_eq!(timeline.len(), 4);
        assert_eq!(timeline[0].id, "git:abcdef123456");
        assert_eq!(timeline[1].id, "local:2");
        assert_eq!(timeline[2].id, "git:123456abcdef");
        assert_eq!(timeline[3].id, "local:1");
        assert_eq!(timeline[1].subtitle, "+2 / -1 | 10 lines");
    }

    #[test]
    fn commit_hash_validation_and_git_log_parser_handle_edge_cases() {
        assert!(is_valid_commit_hash("deadbeef"));
        assert!(!is_valid_commit_hash("abc"));
        assert!(!is_valid_commit_hash("deadbeef;rm -rf /"));
        assert!(!is_valid_commit_hash("zzzz"));

        let sample = "0123456789abcdef\x1f1700000500\x1f2023-11-14 22:21:40 +0000\x1fJane\x1fRefactor parser\n\
                      bad_hash\x1f1700000400\x1f2023-11-14 22:20:00 +0000\x1fJane\x1fIgnored\n";
        let parsed = parse_git_log_entries(sample);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Refactor parser");
        assert_eq!(parsed[0].subtitle, "0123456 | Jane");
        assert_eq!(parsed[0].timestamp_display, "2023-11-14 22:21:40");
    }
}
