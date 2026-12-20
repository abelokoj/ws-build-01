#![forbid(unsafe_code)]
//! Local Git engine for Ecclesia Editor.
//!
//! Provides real-time Histogram gutter diffing, minimal `git apply --cached --unidiff-zero`
//! patch synthesis, 3-way `merge`/`diff3` conflict parsing and resolution, a deterministic
//! commit-graph metro-lane layout engine, interactive rebase planning, Conventional Commits
//! validation, live porcelain blame and workspace status summaries, and a trust-hardened Git
//! CLI runner.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub mod cli;
pub mod commit;
pub mod graph;
pub mod gutter;
pub mod merge;
pub mod rebase;

pub use cli::{
    BranchStatus, FileChangeKind, GitCli, GitCliError, PorcelainStatus, RESTRICTED_GIT_CONFIG_ARGS,
    RepoTrust, StashEntry, StatusEntry, WorktreeInfo, parse_porcelain_v2, parse_stash_list,
    parse_worktree_list,
};
pub use commit::{
    BODY_LINE_LIMIT, CommitFooter, CommitKind, CommitLintWarning, ConventionalCommit,
    HEADER_SOFT_LIMIT, extract_scopes_from_subjects,
};
pub use graph::{
    CommitNode, GraphRow, LaneSegment, SegmentKind, compute_graph_lanes, max_graph_lanes,
};
pub use gutter::{
    GutterHunk, HunkKind, PatchDirection, build_hunk_patch, build_line_range_patch,
    compute_gutter_hunks,
};
pub use merge::{
    ConflictBlock, ConflictChoice, ConflictStyle, parse_conflicts, resolve_all_conflicts,
    resolve_conflict,
};
pub use rebase::{
    RebaseAction, RebaseEntry, RebaseError, RebasePlan, format_rebase_todo, parse_rebase_todo,
    reorder_rebase_entry, set_rebase_action,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Single-line Git blame metadata parsed from `git blame --porcelain` / `--line-porcelain`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BlameLineInfo {
    /// Abbreviated commit hash (typically 7 hex chars, or `"0000000"` for uncommitted lines).
    pub commit_short: String,
    /// Commit author display name.
    pub author: String,
    /// Human-readable relative commit age (e.g. `"3 days ago"`, `"just now"`, `"uncommitted"`).
    pub relative_time: String,
    /// Commit subject line.
    pub summary: String,
}

/// Compact workspace Git status badge for a tracked or untracked file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GitFileBadge {
    /// File has staged or unstaged modifications.
    Modified,
    /// File is newly added to the index.
    Added,
    /// File is deleted in the index or working tree.
    Deleted,
    /// File is untracked in the working tree.
    Untracked,
    /// File was renamed in the index or working tree.
    Renamed,
    /// File has unmerged merge or rebase conflicts.
    Conflicted,
}

impl GitFileBadge {
    /// Returns the compact single-character badge code (`"M"`, `"A"`, `"D"`, `"?"`, `"R"`, `"!"`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Untracked => "?",
            Self::Renamed => "R",
            Self::Conflicted => "!",
        }
    }
}

/// Aggregated branch, file-change counts, and per-file badges for a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkspaceGitSummary {
    /// Current branch name (or detached `HEAD` label), if inside a Git repository.
    pub branch: Option<String>,
    /// Number of newly added files.
    pub added: usize,
    /// Number of modified, renamed, or conflicted files.
    pub modified: usize,
    /// Number of deleted files.
    pub deleted: usize,
    /// Number of untracked files.
    pub untracked: usize,
    /// Per-file status badges keyed by full path under the workspace root.
    pub file_badges: HashMap<PathBuf, GitFileBadge>,
}

/// Configures a non-interactive, windowless (on Windows) read-only `git` command in
/// `workspace_root`.
fn build_silent_git_command(workspace_root: &Path, subcommand_args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(workspace_root)
        .args(RESTRICTED_GIT_CONFIG_ARGS)
        .args(subcommand_args)
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Resolves `file_path` to a forward-slash relative path inside `workspace_root`, rejecting
/// traversal outside the repository root.
fn relative_repo_path(workspace_root: &Path, file_path: &Path) -> Option<String> {
    let rel_buf: PathBuf = if let Ok(stripped) = file_path.strip_prefix(workspace_root) {
        stripped.to_path_buf()
    } else if file_path.is_absolute() {
        let canon_root = std::fs::canonicalize(workspace_root).ok()?;
        let canon_file = std::fs::canonicalize(file_path).ok()?;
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

fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn format_relative_time(author_time: i64, now_secs: i64) -> String {
    let delta = now_secs.saturating_sub(author_time);
    if delta < 60 {
        "just now".to_owned()
    } else if delta < 3_600 {
        let mins = delta / 60;
        if mins == 1 {
            "1 min ago".to_owned()
        } else {
            format!("{mins} mins ago")
        }
    } else if delta < 86_400 {
        let hours = delta / 3_600;
        if hours == 1 {
            "1 hour ago".to_owned()
        } else {
            format!("{hours} hours ago")
        }
    } else if delta < 2_592_000 {
        let days = delta / 86_400;
        if days == 1 {
            "1 day ago".to_owned()
        } else {
            format!("{days} days ago")
        }
    } else if delta < 31_536_000 {
        let months = delta / 2_592_000;
        if months == 1 {
            "1 month ago".to_owned()
        } else {
            format!("{months} months ago")
        }
    } else {
        let years = delta / 31_536_000;
        if years == 1 {
            "1 year ago".to_owned()
        } else {
            format!("{years} years ago")
        }
    }
}

fn parse_porcelain_blame_at(stdout: &str, now_secs: i64) -> HashMap<u32, BlameLineInfo> {
    #[derive(Default, Clone)]
    struct CachedCommit {
        author: String,
        author_time: Option<i64>,
        summary: String,
    }

    let mut result = HashMap::new();
    let mut commit_cache: HashMap<String, CachedCommit> = HashMap::new();
    let mut current_sha: Option<String> = None;
    let mut current_line: Option<u32> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with('\t') {
            if let (Some(sha), Some(line_idx)) = (current_sha.take(), current_line.take()) {
                let meta = commit_cache.get(&sha).cloned().unwrap_or_default();
                let is_uncommitted = !sha.is_empty() && sha.bytes().all(|b| b == b'0');
                let commit_short = sha.chars().take(7).collect::<String>();
                let relative_time = if is_uncommitted {
                    "uncommitted".to_owned()
                } else if let Some(ts) = meta.author_time {
                    format_relative_time(ts, now_secs)
                } else {
                    String::new()
                };
                result.insert(
                    line_idx,
                    BlameLineInfo {
                        commit_short,
                        author: meta.author,
                        relative_time,
                        summary: meta.summary,
                    },
                );
            }
            continue;
        }

        if current_sha.is_none() {
            let mut parts = line.split_ascii_whitespace();
            if let (Some(sha), Some(_orig), Some(final_line)) =
                (parts.next(), parts.next(), parts.next())
                && sha.len() >= 40
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(final_one_based) = final_line.parse::<u32>()
            {
                current_sha = Some(sha.to_owned());
                current_line = Some(final_one_based.saturating_sub(1));
                commit_cache.entry(sha.to_owned()).or_default();
            }
            continue;
        }

        if let Some(sha) = current_sha.as_deref()
            && let Some(entry) = commit_cache.get_mut(sha)
        {
            if let Some(author) = line.strip_prefix("author ") {
                entry.author = author.to_owned();
            } else if let Some(ts_str) = line.strip_prefix("author-time ") {
                if let Ok(ts) = ts_str.trim().parse::<i64>() {
                    entry.author_time = Some(ts);
                }
            } else if let Some(summary) = line.strip_prefix("summary ") {
                entry.summary = summary.to_owned();
            }
        }
    }

    result
}

/// Parses `git blame --porcelain` or `git blame --line-porcelain` output into a map keyed by
/// 0-based line index.
#[must_use]
pub fn parse_porcelain_blame(stdout: &str) -> HashMap<u32, BlameLineInfo> {
    parse_porcelain_blame_at(stdout, current_unix_secs())
}

/// Runs `git blame --line-porcelain` for `file_path` inside `workspace_root` and returns
/// 0-based line blame metadata, failing gracefully with an empty map if Git is unavailable or
/// the file is not tracked.
#[must_use]
pub fn file_blame_lines(workspace_root: &Path, file_path: &Path) -> HashMap<u32, BlameLineInfo> {
    let Some(rel_path) = relative_repo_path(workspace_root, file_path) else {
        return HashMap::new();
    };
    let Ok(output) = build_silent_git_command(
        workspace_root,
        &["blame", "--line-porcelain", "--", &rel_path],
    )
    .output() else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_porcelain_blame(&stdout)
}

fn unquote_porcelain_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        trimmed.to_owned()
    }
}

fn parse_porcelain_v1_branch(header: &str) -> Option<String> {
    let rest = header.trim();
    if rest.is_empty() {
        return None;
    }
    if rest.starts_with("HEAD ") || rest == "HEAD" {
        return Some("HEAD".to_owned());
    }
    let stripped = rest
        .strip_prefix("No commits yet on ")
        .or_else(|| rest.strip_prefix("Initial commit on "))
        .unwrap_or(rest);
    let branch = stripped
        .split("...")
        .next()
        .unwrap_or(stripped)
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .trim();
    if branch.is_empty() {
        None
    } else {
        Some(branch.to_owned())
    }
}

fn classify_porcelain_v1_xy(x: u8, y: u8) -> Option<GitFileBadge> {
    match (x, y) {
        (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Some(GitFileBadge::Conflicted),
        (b'?', b'?') => Some(GitFileBadge::Untracked),
        (b'!', b'!') => None,
        (b'R', _) | (_, b'R') => Some(GitFileBadge::Renamed),
        (b'D', _) | (_, b'D') => Some(GitFileBadge::Deleted),
        (b'A', _) | (_, b'A') => Some(GitFileBadge::Added),
        (b'M' | b'T' | b'C', _) | (_, b'M' | b'T' | b'C') => Some(GitFileBadge::Modified),
        _ => None,
    }
}

/// Parses `git status --porcelain=v1 -b` output into a [`WorkspaceGitSummary`].
#[must_use]
pub fn parse_status_porcelain_v1(workspace_root: &Path, stdout: &str) -> WorkspaceGitSummary {
    let mut summary = WorkspaceGitSummary::default();

    for raw_line in stdout.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        if let Some(branch_header) = line.strip_prefix("## ") {
            summary.branch = parse_porcelain_v1_branch(branch_header);
            continue;
        }
        let bytes = line.as_bytes();
        if bytes.len() < 4 || bytes[2] != b' ' {
            continue;
        }
        let Some(badge) = classify_porcelain_v1_xy(bytes[0], bytes[1]) else {
            continue;
        };
        let path_field = &line[3..];
        let target_rel = if badge == GitFileBadge::Renamed {
            path_field
                .rsplit_once(" -> ")
                .map_or(path_field, |(_, dest)| dest)
        } else {
            path_field
        };
        let rel = unquote_porcelain_path(target_rel);
        if rel.is_empty() {
            continue;
        }
        let full_path = workspace_root.join(rel);
        match badge {
            GitFileBadge::Added => summary.added += 1,
            GitFileBadge::Modified | GitFileBadge::Renamed | GitFileBadge::Conflicted => {
                summary.modified += 1;
            }
            GitFileBadge::Deleted => summary.deleted += 1,
            GitFileBadge::Untracked => summary.untracked += 1,
        }
        summary.file_badges.insert(full_path, badge);
    }

    summary
}

/// Inspects `workspace_root` using `git status --porcelain=v1 -b` and returns its branch,
/// diff counts, and per-file badges, failing gracefully with an empty summary when not in a
/// Git repository or when `git` is unavailable.
#[must_use]
pub fn inspect_workspace_git_summary(workspace_root: &Path) -> WorkspaceGitSummary {
    let Ok(output) =
        build_silent_git_command(workspace_root, &["status", "--porcelain=v1", "-b"]).output()
    else {
        return WorkspaceGitSummary::default();
    };
    if !output.status.success() {
        return WorkspaceGitSummary::default();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_status_porcelain_v1(workspace_root, &stdout)
}

/// Returns the UTF-8 contents of `file_path` at `HEAD` via `git show HEAD:<rel_path>` so
/// callers can compute live gutter diff bars with [`compute_gutter_hunks`].
#[must_use]
pub fn head_file_content(workspace_root: &Path, file_path: &Path) -> Option<String> {
    let rel_path = relative_repo_path(workspace_root, file_path)?;
    let spec = format!("HEAD:{rel_path}");
    let output = build_silent_git_command(workspace_root, &["show", &spec])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn gutter_hunks_and_hunk_patch_synthesis() {
        let before = "line1\nline2\nline3\nline4\n";
        let after = "line1\nline2-mod\nline2-extra\nline3\n";

        let hunks = compute_gutter_hunks(before, after);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].kind, HunkKind::Modified);
        assert_eq!(hunks[0].before_range(), 1..2);
        assert_eq!(hunks[0].after_range(), 1..3);
        assert_eq!(hunks[1].kind, HunkKind::Deleted);
        assert_eq!(hunks[1].before_range(), 3..4);
        assert_eq!(hunks[1].after_range(), 4..4);

        let stage_patch = build_hunk_patch(
            "src\\main.rs",
            before,
            after,
            &hunks[0],
            PatchDirection::Stage,
        )
        .expect("should build hunk patch");
        assert!(stage_patch.contains("diff --git a/src/main.rs b/src/main.rs\n"));
        assert!(stage_patch.contains("@@ -2,1 +2,2 @@\n"));
        assert!(stage_patch.contains("-line2\n"));
        assert!(stage_patch.contains("+line2-mod\n+line2-extra\n"));

        let unstage_patch = build_hunk_patch(
            "src/main.rs",
            before,
            after,
            &hunks[0],
            PatchDirection::Unstage,
        )
        .expect("should build unstage patch");
        assert!(unstage_patch.contains("@@ -2,2 +2,1 @@\n"));
        assert!(unstage_patch.contains("-line2-mod\n-line2-extra\n+line2\n"));
    }

    #[test]
    fn line_range_patch_selects_partial_lines_and_handles_no_trailing_newline() {
        let before = "a\nb\nc\nd";
        let after = "a\nB\nC\nd";

        // Select only line index 2 (`C`) out of the modified hunk `1..3`.
        let patch = build_line_range_patch("file.txt", before, after, 2..3, PatchDirection::Stage)
            .expect("should build partial line-range patch");
        assert!(patch.contains("@@ -3,1 +3,1 @@\n-c\n+C\n"));
        assert!(!patch.contains("-b\n"));
        assert!(!patch.contains("+B\n"));

        // Ensure EOF missing-newline marker is emitted when patching the last line.
        let before_eof = "first\nlast";
        let after_eof = "first\nlast_edited";
        let eof_patch = build_line_range_patch(
            "file.txt",
            before_eof,
            after_eof,
            1..2,
            PatchDirection::Stage,
        )
        .expect("should build EOF patch");
        assert!(eof_patch.contains("\\ No newline at end of file\n"));
    }

    #[test]
    fn diff3_conflict_parsing_and_all_resolutions() {
        let doc = "\
top
<<<<<<< HEAD
ours line 1
ours line 2
||||||| base-commit
base line
=======
theirs line
>>>>>>> feature/branch
bottom
";
        let conflicts = parse_conflicts(doc);
        assert_eq!(conflicts.len(), 1);
        let c = &conflicts[0];
        assert_eq!(c.style, ConflictStyle::Diff3);
        assert_eq!(c.current_label, "HEAD");
        assert_eq!(c.base_label.as_deref(), Some("base-commit"));
        assert_eq!(c.incoming_label, "feature/branch");
        assert_eq!(c.current_text, "ours line 1\nours line 2\n");
        assert_eq!(c.base_text.as_deref(), Some("base line\n"));
        assert_eq!(c.incoming_text, "theirs line\n");

        assert_eq!(
            resolve_conflict(doc, 0, ConflictChoice::Current).unwrap(),
            "top\nours line 1\nours line 2\nbottom\n"
        );
        assert_eq!(
            resolve_conflict(doc, 0, ConflictChoice::Incoming).unwrap(),
            "top\ntheirs line\nbottom\n"
        );
        assert_eq!(
            resolve_conflict(doc, 0, ConflictChoice::BothCurrentFirst).unwrap(),
            "top\nours line 1\nours line 2\ntheirs line\nbottom\n"
        );
        assert_eq!(
            resolve_conflict(doc, 0, ConflictChoice::BothIncomingFirst).unwrap(),
            "top\ntheirs line\nours line 1\nours line 2\nbottom\n"
        );
        assert!(resolve_conflict(doc, 1, ConflictChoice::Current).is_none());
    }

    #[test]
    fn merge_conflict_standard_two_way_resolution() {
        let doc = "before\n<<<<<<< ours\nA\n=======\nB\n>>>>>>> theirs\nafter\n";
        let conflicts = parse_conflicts(doc);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].style, ConflictStyle::Merge);
        assert!(conflicts[0].base_text.is_none());
        assert_eq!(
            resolve_all_conflicts(doc, ConflictChoice::Incoming),
            "before\nB\nafter\n"
        );
    }

    #[test]
    fn commit_graph_metro_lane_branch_and_merge_layout() {
        // Diamond graph:
        //   M (parents: A, B)
        //   B (parent: R)
        //   A (parent: R)
        //   R (root)
        let commits = vec![
            CommitNode {
                hash: "M".into(),
                parents: vec!["A".into(), "B".into()],
            },
            CommitNode {
                hash: "B".into(),
                parents: vec!["R".into()],
            },
            CommitNode {
                hash: "A".into(),
                parents: vec!["R".into()],
            },
            CommitNode {
                hash: "R".into(),
                parents: vec![],
            },
        ];

        let rows = compute_graph_lanes(&commits);
        assert_eq!(rows.len(), 4);

        // M is at col 0, merges from col 1 (B).
        assert_eq!(rows[0].column, 0);
        assert!(rows[0].is_merge);
        assert!(
            rows[0]
                .segments
                .iter()
                .any(|s| { s.kind == SegmentKind::MergeIn && s.from_col == 0 && s.to_col == 1 })
        );

        // B is on col 1 while col 0 passes straight through waiting for A.
        assert_eq!(rows[1].column, 1);
        assert!(
            rows[1]
                .segments
                .iter()
                .any(|s| { s.kind == SegmentKind::Straight && s.from_col == 0 && s.to_col == 0 })
        );

        // A is on col 0 while col 1 passes straight through waiting for R.
        assert_eq!(rows[2].column, 0);

        // R is on col 0 and collapses col 1 into col 0.
        assert_eq!(rows[3].column, 0);
        assert!(rows[3].is_root);
        assert!(rows[3].segments.iter().any(|s| {
            s.kind == SegmentKind::BranchCollapse && s.from_col == 1 && s.to_col == 0
        }));
        assert_eq!(max_graph_lanes(&rows), 2);
    }

    #[test]
    fn interactive_rebase_round_trip_reorder_and_validation() {
        let todo = "\
# Rebase plan
p 1111111 feat: initial
r 2222222 fix: typo
x cargo test
b
d 3333333 chore: temp
";
        let mut plan = RebasePlan::parse(todo).expect("valid rebase todo");
        assert_eq!(plan.entries.len(), 5);
        assert_eq!(plan.entries[0].action, RebaseAction::Pick);
        assert_eq!(plan.entries[1].action, RebaseAction::Reword);
        assert_eq!(plan.entries[2].action, RebaseAction::Exec);
        assert_eq!(plan.entries[2].message, "cargo test");
        assert_eq!(plan.entries[3].action, RebaseAction::Break);
        assert_eq!(plan.entries[4].action, RebaseAction::Drop);

        plan.set_action(1, RebaseAction::Squash).unwrap();
        assert!(plan.validate().is_ok());

        // Reordering squash entry before the first kept commit should fail validation.
        plan.reorder(1, 0).unwrap();
        assert_eq!(
            plan.validate(),
            Err(RebaseError::InvalidFirstAction {
                action: RebaseAction::Squash
            })
        );

        // Move back and verify canonical formatting round-trip.
        plan.reorder(0, 1).unwrap();
        let formatted = plan.format();
        let reparsed = parse_rebase_todo(&formatted).expect("formatted todo must reparse");
        assert_eq!(reparsed, plan.entries);
    }

    #[test]
    fn conventional_commit_validation_and_scope_extraction() {
        let commit = ConventionalCommit {
            kind: CommitKind::Feat,
            scope: Some("git".into()),
            breaking: true,
            subject: "add hardened commit composer with a deliberately very long subject line."
                .into(),
            body: Some("a".repeat(80)),
            footers: vec![CommitFooter {
                token: "Closes".into(),
                value: "#42".into(),
            }],
        };

        let warnings = commit.validate();
        assert!(warnings.contains(&CommitLintWarning::SubjectEndsWithPeriod));
        assert!(warnings.iter().any(|w| matches!(
            w,
            CommitLintWarning::HeaderExceedsHardLimit { limit: 72, .. }
        )));
        assert!(warnings.iter().any(|w| matches!(
            w,
            CommitLintWarning::BodyLineTooLong {
                line: 1,
                len: 80,
                limit: 72
            }
        )));

        let formatted = commit.format();
        let parsed = ConventionalCommit::parse(&formatted).expect("should parse back");
        assert_eq!(parsed.kind, CommitKind::Feat);
        assert_eq!(parsed.scope.as_deref(), Some("git"));
        assert!(parsed.breaking);
        assert_eq!(parsed.footers.len(), 1);

        let scopes = extract_scopes_from_subjects([
            "feat(git): graph",
            "fix(forge)!: ssh alias",
            "docs: readme",
            "refactor(git): cleanup",
        ]);
        assert_eq!(scopes, vec!["forge".to_owned(), "git".to_owned()]);
    }

    #[test]
    fn restricted_git_cli_injects_hardening_flags() {
        let restricted = GitCli::new("/tmp/untrusted", RepoTrust::Restricted);
        let args = restricted.build_args(&["status", "--porcelain=v2"]);
        let expected_hooks = if cfg!(windows) {
            "core.hooksPath=NUL"
        } else {
            "core.hooksPath=/dev/null"
        };
        assert_eq!(
            args,
            vec![
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                expected_hooks,
                "-c",
                "protocol.ext.allow=never",
                "-c",
                "core.sshCommand=false",
                "-c",
                "core.editor=false",
                "-c",
                "core.askPass=",
                "-c",
                "credential.helper=",
                "-c",
                "diff.external=",
                "status",
                "--porcelain=v2",
            ]
        );

        let trusted = GitCli::new("/tmp/trusted", RepoTrust::Trusted);
        assert_eq!(trusted.build_args(&["status"]), vec!["status"]);
    }

    #[test]
    fn rebase_rejects_injection_and_gutter_rejects_traversal_and_cli_redacts_creds() {
        let malicious_plan = RebasePlan {
            entries: vec![RebaseEntry {
                action: RebaseAction::Pick,
                commit_hash: Some("1111111\nexec pwned".to_owned()),
                message: "feat: ok\nexec evil".to_owned(),
            }],
        };
        assert!(matches!(
            malicious_plan.validate(),
            Err(RebaseError::InvalidMessage { .. })
        ));
        let formatted = malicious_plan.format();
        assert_eq!(formatted.lines().count(), 1);
        assert!(!formatted.contains("\nexec"));

        let bad_hash_plan = RebasePlan {
            entries: vec![RebaseEntry {
                action: RebaseAction::Pick,
                commit_hash: Some("1111111\0bad".to_owned()),
                message: "clean".to_owned(),
            }],
        };
        assert!(matches!(
            bad_hash_plan.validate(),
            Err(RebaseError::InvalidCommitHash { .. })
        ));

        let before = "a\nb\n";
        let after = "a\nB\n";
        let hunks = compute_gutter_hunks(before, after);
        assert!(
            build_hunk_patch(
                "../evil.txt",
                before,
                after,
                &hunks[0],
                PatchDirection::Stage
            )
            .is_none()
        );
        assert!(
            build_hunk_patch(
                "src/a\n+++ b/evil",
                before,
                after,
                &hunks[0],
                PatchDirection::Stage
            )
            .is_none()
        );
        assert!(
            build_hunk_patch("src/a\0b", before, after, &hunks[0], PatchDirection::Stage).is_none()
        );

        let redacted = cli::redact_url_credentials(
            "fatal: could not access https://alice:ghp_secret@github.com/org/repo.git",
        );
        assert!(!redacted.contains("ghp_secret"));
        assert!(redacted.contains("https://[REDACTED]@github.com/org/repo.git"));
    }

    #[test]
    fn porcelain_v2_worktree_and_stash_parsers() {
        let status_out = "\
# branch.oid 0123456789abcdef
# branch.head main
# branch.upstream origin/main
# branch.ab +2 -1
1 M. N... 100644 100644 100644 aaa bbb src/lib.rs
2 R. N... 100644 100644 100644 aaa bbb R100 src/new.rs\tsrc/old.rs
u UU N... 100644 100644 100644 100644 a b c src/conflict.rs
? untracked.txt
";
        let status = parse_porcelain_v2(status_out);
        assert_eq!(status.branch.head.as_deref(), Some("main"));
        assert_eq!(status.branch.ahead, 2);
        assert_eq!(status.branch.behind, 1);
        assert_eq!(status.entries.len(), 4);
        assert_eq!(status.entries[0].index_status, FileChangeKind::Modified);
        assert_eq!(status.entries[1].orig_path.as_deref(), Some("src/old.rs"));
        assert!(status.entries[2].unmerged);
        assert_eq!(status.entries[3].worktree_status, FileChangeKind::Untracked);

        let worktrees_out = "\
worktree /repo/main
HEAD 1111111
branch refs/heads/main

worktree /repo/wt-feature
HEAD 2222222
branch refs/heads/feat/login
locked active workspace

worktree /repo/wt-detached
HEAD 3333333
detached
prunable gitdir missing
";
        let wts = parse_worktree_list(worktrees_out);
        assert_eq!(wts.len(), 3);
        assert!(wts[0].is_main);
        assert_eq!(wts[0].path, PathBuf::from("/repo/main"));
        assert_eq!(wts[0].short_branch(), Some("main"));
        assert!(!wts[1].is_main);
        assert!(wts[1].is_locked);
        assert_eq!(wts[1].lock_reason.as_deref(), Some("active workspace"));
        assert_eq!(wts[1].short_branch(), Some("feat/login"));
        assert!(wts[2].is_detached);
        assert!(wts[2].is_prunable);

        let stashes_out = "stash@{0}\0aaaa1111\0WIP on main: 1234567 quick save\nstash@{1}\0bbbb2222\0On feat/x: custom note\n";
        let stashes = parse_stash_list(stashes_out);
        assert_eq!(stashes.len(), 2);
        assert_eq!(stashes[0].index, 0);
        assert_eq!(stashes[0].oid.as_deref(), Some("aaaa1111"));
        assert_eq!(stashes[0].branch.as_deref(), Some("main"));
        assert_eq!(stashes[0].message, "1234567 quick save");
        assert_eq!(stashes[1].branch.as_deref(), Some("feat/x"));
        assert_eq!(stashes[1].message, "custom note");
    }

    #[test]
    fn porcelain_blame_parses_line_porcelain_repeated_commits_and_uncommitted_lines() {
        let now = 1_700_500_000_i64;
        let three_days_ago = now - 3 * 86_400;
        let two_hours_ago = now - 2 * 3_600;
        let sample = format!(
            "\
1234567890abcdef1234567890abcdef12345678 1 1 2
author Ada Lovelace
author-mail <ada@example.com>
author-time {three_days_ago}
author-tz +0000
committer Ada Lovelace
committer-mail <ada@example.com>
committer-time {three_days_ago}
committer-tz +0000
summary feat: add gutter blame
filename src/lib.rs
\tfn main() {{}}
1234567890abcdef1234567890abcdef12345678 2 2
\tprintln!(\"hi\");
abcdef1234567890abcdef1234567890abcdef12 3 3 1
author Grace Hopper
author-time {two_hours_ago}
summary fix: handle CRLF lines
filename src/lib.rs
\tlet x = 1;
0000000000000000000000000000000000000000 4 4 1
author Not Committed Yet
author-time {now}
summary Version of src/lib.rs from working tree
filename src/lib.rs
\tlet y = 2;
"
        );

        let parsed = parse_porcelain_blame_at(&sample, now);
        assert_eq!(parsed.len(), 4);

        let l0 = parsed.get(&0).expect("line 0 blame");
        assert_eq!(l0.commit_short, "1234567");
        assert_eq!(l0.author, "Ada Lovelace");
        assert_eq!(l0.relative_time, "3 days ago");
        assert_eq!(l0.summary, "feat: add gutter blame");

        // Second line reuses cached commit metadata from short porcelain format.
        let l1 = parsed.get(&1).expect("line 1 blame");
        assert_eq!(l1, l0);

        let l2 = parsed.get(&2).expect("line 2 blame");
        assert_eq!(l2.commit_short, "abcdef1");
        assert_eq!(l2.author, "Grace Hopper");
        assert_eq!(l2.relative_time, "2 hours ago");
        assert_eq!(l2.summary, "fix: handle CRLF lines");

        let l3 = parsed.get(&3).expect("line 3 uncommitted blame");
        assert_eq!(l3.commit_short, "0000000");
        assert_eq!(l3.author, "Not Committed Yet");
        assert_eq!(l3.relative_time, "uncommitted");

        // Public wrapper also parses valid blame without panicking.
        let via_public = parse_porcelain_blame(&sample);
        assert_eq!(via_public.len(), 4);
        assert_eq!(via_public[&0].commit_short, "1234567");
    }

    #[test]
    fn porcelain_v1_status_parses_branch_counts_and_all_badge_codes() {
        let root = Path::new("/workspace/ecclesia");
        let stdout = "\
## main...origin/main [ahead 1]
M  src/staged_mod.rs
 M src/worktree_mod.rs
A  src/new_file.rs
D  src/removed.rs
?? notes/todo.md
R  src/old_name.rs -> src/new_name.rs
UU src/conflict.rs
!! target/ignored.bin
";
        let summary = parse_status_porcelain_v1(root, stdout);
        assert_eq!(summary.branch.as_deref(), Some("main"));
        assert_eq!(summary.added, 1);
        assert_eq!(summary.modified, 4); // M ,  M, R , UU
        assert_eq!(summary.deleted, 1);
        assert_eq!(summary.untracked, 1);
        assert_eq!(summary.file_badges.len(), 7);

        assert_eq!(
            summary.file_badges.get(&root.join("src/staged_mod.rs")),
            Some(&GitFileBadge::Modified)
        );
        assert_eq!(
            summary.file_badges.get(&root.join("src/worktree_mod.rs")),
            Some(&GitFileBadge::Modified)
        );
        assert_eq!(
            summary.file_badges.get(&root.join("src/new_file.rs")),
            Some(&GitFileBadge::Added)
        );
        assert_eq!(
            summary.file_badges.get(&root.join("src/removed.rs")),
            Some(&GitFileBadge::Deleted)
        );
        assert_eq!(
            summary.file_badges.get(&root.join("notes/todo.md")),
            Some(&GitFileBadge::Untracked)
        );
        assert_eq!(
            summary.file_badges.get(&root.join("src/new_name.rs")),
            Some(&GitFileBadge::Renamed)
        );
        assert_eq!(
            summary.file_badges.get(&root.join("src/conflict.rs")),
            Some(&GitFileBadge::Conflicted)
        );

        assert_eq!(GitFileBadge::Modified.code(), "M");
        assert_eq!(GitFileBadge::Added.code(), "A");
        assert_eq!(GitFileBadge::Deleted.code(), "D");
        assert_eq!(GitFileBadge::Untracked.code(), "?");
        assert_eq!(GitFileBadge::Renamed.code(), "R");
        assert_eq!(GitFileBadge::Conflicted.code(), "!");

        // Initial branch and detached HEAD headers parse cleanly.
        let initial = parse_status_porcelain_v1(root, "## No commits yet on dev\n");
        assert_eq!(initial.branch.as_deref(), Some("dev"));
        let detached = parse_status_porcelain_v1(root, "## HEAD (no branch)\n");
        assert_eq!(detached.branch.as_deref(), Some("HEAD"));
    }

    #[test]
    fn non_repo_git_helpers_fail_gracefully() {
        let missing = Path::new("Z:\\__nonexistent_ecclesia_git_dir__");
        assert!(file_blame_lines(missing, &missing.join("a.rs")).is_empty());
        assert_eq!(
            inspect_workspace_git_summary(missing),
            WorkspaceGitSummary::default()
        );
        assert!(head_file_content(missing, &missing.join("a.rs")).is_none());
    }
}
