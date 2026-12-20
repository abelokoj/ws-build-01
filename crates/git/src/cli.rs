//! Hardened Git CLI runner, porcelain-v2 status parser, worktree listing parser, and stash parser.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Safety posture for executing Git commands against a repository.
///
/// Defaults to [`RepoTrust::Restricted`] so untrusted cloned repositories cannot execute
/// arbitrary commands via `.git/config` `core.fsmonitor`, `core.hooksPath`, or `protocol.ext`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RepoTrust {
    /// Repository has been explicitly trusted by the user.
    Trusted,
    /// Untrusted repository: neutralizes `.git/config` RCE vectors on every invocation.
    #[default]
    Restricted,
}

#[cfg(windows)]
const NULL_HOOKS_PATH_CONFIG: &str = "core.hooksPath=NUL";

#[cfg(not(windows))]
const NULL_HOOKS_PATH_CONFIG: &str = "core.hooksPath=/dev/null";

/// Security-hardening flags automatically injected in [`RepoTrust::Restricted`] mode.
pub const RESTRICTED_GIT_CONFIG_ARGS: &[&str] = &[
    "--no-pager",
    "-c",
    "core.fsmonitor=false",
    "-c",
    NULL_HOOKS_PATH_CONFIG,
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
];

/// Errors returned by [`GitCli`] invocations and parsers.
#[derive(Debug, Error)]
pub enum GitCliError {
    /// Failed to spawn or communicate with the `git` process.
    #[error("failed to execute git: {0}")]
    Io(#[from] std::io::Error),
    /// Git exited with a non-zero status code.
    #[error("git {args:?} exited with status {code:?}: {stderr}")]
    NonZeroExit {
        /// Arguments passed to the `git` executable.
        args: Vec<String>,
        /// Process exit code, if available.
        code: Option<i32>,
        /// Captured standard error output.
        stderr: String,
    },
    /// Git output was not valid UTF-8.
    #[error("git output was not valid UTF-8: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),
}

/// Hardened Git CLI runner bound to a repository working directory.
#[derive(Debug, Clone)]
pub struct GitCli {
    repo_dir: PathBuf,
    git_binary: PathBuf,
    trust: RepoTrust,
    extra_env: Vec<(String, String)>,
}

impl GitCli {
    /// Creates a new [`GitCli`] targeting `repo_dir` with the specified [`RepoTrust`] level.
    #[must_use]
    pub fn new(repo_dir: impl Into<PathBuf>, trust: RepoTrust) -> Self {
        Self {
            repo_dir: repo_dir.into(),
            git_binary: PathBuf::from("git"),
            trust,
            extra_env: Vec::new(),
        }
    }

    /// Overrides the `git` executable path.
    #[must_use]
    pub fn with_binary(mut self, binary: impl Into<PathBuf>) -> Self {
        self.git_binary = binary.into();
        self
    }

    /// Appends an environment variable override (such as `GIT_SSH_COMMAND`) to child invocations.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    /// Returns the configured [`RepoTrust`] level.
    #[must_use]
    pub fn trust(&self) -> RepoTrust {
        self.trust
    }

    /// Returns the target repository directory.
    #[must_use]
    pub fn repo_dir(&self) -> &Path {
        &self.repo_dir
    }

    /// Builds the full argument list for a Git invocation, injecting hardening flags in
    /// [`RepoTrust::Restricted`] mode.
    #[must_use]
    pub fn build_args(&self, subcommand_args: &[&str]) -> Vec<String> {
        let mut args = Vec::with_capacity(
            subcommand_args.len()
                + if self.trust == RepoTrust::Restricted {
                    RESTRICTED_GIT_CONFIG_ARGS.len()
                } else {
                    0
                },
        );
        if self.trust == RepoTrust::Restricted {
            for &flag in RESTRICTED_GIT_CONFIG_ARGS {
                args.push(flag.to_owned());
            }
        }
        for &arg in subcommand_args {
            args.push(arg.to_owned());
        }
        args
    }

    /// Runs a Git subcommand and returns its UTF-8 standard output.
    pub fn run(&self, subcommand_args: &[&str]) -> Result<String, GitCliError> {
        let args = self.build_args(subcommand_args);
        let safe_args = redact_args(&args);
        log::debug!(
            "running git in {:?} with args {:?}",
            self.repo_dir,
            safe_args
        );

        let mut cmd = Command::new(&self.git_binary);
        cmd.current_dir(&self.repo_dir)
            .args(&args)
            .env("GIT_TERMINAL_PROMPT", "0");
        for (k, v) in &self.extra_env {
            cmd.env(k, v);
        }

        let output = cmd.output()?;
        if !output.status.success() {
            let stderr = redact_url_credentials(&String::from_utf8_lossy(&output.stderr));
            return Err(GitCliError::NonZeroExit {
                args: safe_args,
                code: output.status.code(),
                stderr,
            });
        }
        Ok(String::from_utf8(output.stdout)?)
    }

    /// Runs a Git subcommand with `stdin_data` piped into standard input on a scoped worker
    /// thread so large inputs cannot deadlock against stdout/stderr pipe buffers.
    pub fn run_with_stdin(
        &self,
        subcommand_args: &[&str],
        stdin_data: &str,
    ) -> Result<String, GitCliError> {
        let args = self.build_args(subcommand_args);
        let safe_args = redact_args(&args);
        log::debug!(
            "running git (piped stdin) in {:?} with args {:?}",
            self.repo_dir,
            safe_args
        );

        let mut cmd = Command::new(&self.git_binary);
        cmd.current_dir(&self.repo_dir)
            .args(&args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &self.extra_env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take();
        let (write_res, output_res) = std::thread::scope(|scope| {
            let writer = scope.spawn(move || -> std::io::Result<()> {
                if let Some(mut pipe) = stdin {
                    pipe.write_all(stdin_data.as_bytes())?;
                }
                Ok(())
            });
            let output_res = child.wait_with_output();
            let write_res = writer
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("git stdin writer thread panicked")));
            (write_res, output_res)
        });

        let output = output_res?;
        if let Err(err) = write_res
            && (err.kind() != std::io::ErrorKind::BrokenPipe || output.status.success())
        {
            return Err(GitCliError::Io(err));
        }

        if !output.status.success() {
            let stderr = redact_url_credentials(&String::from_utf8_lossy(&output.stderr));
            return Err(GitCliError::NonZeroExit {
                args: safe_args,
                code: output.status.code(),
                stderr,
            });
        }
        Ok(String::from_utf8(output.stdout)?)
    }

    /// Queries repository status via `git status --porcelain=v2 --branch`.
    pub fn status(&self) -> Result<PorcelainStatus, GitCliError> {
        let output = self.run(&["status", "--porcelain=v2", "--branch"])?;
        Ok(parse_porcelain_v2(&output))
    }

    /// Lists all Git worktrees via `git worktree list --porcelain`.
    pub fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, GitCliError> {
        let output = self.run(&["worktree", "list", "--porcelain"])?;
        Ok(parse_worktree_list(&output))
    }

    /// Lists all stashes via `git stash list --format=%gd%x00%H%x00%gs`.
    pub fn list_stashes(&self) -> Result<Vec<StashEntry>, GitCliError> {
        let output = self.run(&["stash", "list", "--format=%gd%x00%H%x00%gs"])?;
        Ok(parse_stash_list(&output))
    }

    /// Applies a synthesized zero-context patch directly to the Git index via
    /// `git apply --cached --unidiff-zero`.
    pub fn apply_cached_patch(&self, patch: &str) -> Result<(), GitCliError> {
        let _ = self.run_with_stdin(&["apply", "--cached", "--unidiff-zero"], patch)?;
        Ok(())
    }
}

/// File status code reported in Git porcelain v2 index or worktree columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileChangeKind {
    /// No change (`.`).
    Unmodified,
    /// Modified contents (`M`).
    Modified,
    /// File type changed, e.g., regular file to symlink (`T`).
    FileTypeChanged,
    /// Added to index (`A`).
    Added,
    /// Deleted (`D`).
    Deleted,
    /// Renamed (`R`).
    Renamed,
    /// Copied (`C`).
    Copied,
    /// Updated but unmerged conflict (`U`).
    UpdatedButUnmerged,
    /// Untracked file (`?`).
    Untracked,
    /// Ignored file (`!`).
    Ignored,
}

impl FileChangeKind {
    fn from_xy_char(ch: char) -> Self {
        match ch {
            'M' => Self::Modified,
            'T' => Self::FileTypeChanged,
            'A' => Self::Added,
            'D' => Self::Deleted,
            'R' => Self::Renamed,
            'C' => Self::Copied,
            'U' => Self::UpdatedButUnmerged,
            '?' => Self::Untracked,
            '!' => Self::Ignored,
            _ => Self::Unmodified,
        }
    }
}

/// Branch header metadata parsed from `git status --porcelain=v2 --branch`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BranchStatus {
    /// Current `HEAD` commit OID, or `None` on an unborn initial branch.
    pub oid: Option<String>,
    /// Active branch name, or `None` when detached.
    pub head: Option<String>,
    /// Configured upstream tracking branch, if any.
    pub upstream: Option<String>,
    /// Number of commits ahead of upstream.
    pub ahead: u32,
    /// Number of commits behind upstream.
    pub behind: u32,
    /// `true` when `HEAD` is detached.
    pub detached: bool,
}

/// One file status record parsed from `git status --porcelain=v2`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusEntry {
    /// Repository-relative path of the file.
    pub path: String,
    /// Original path prior to rename or copy, when applicable.
    pub orig_path: Option<String>,
    /// Status in the staging area (index).
    pub index_status: FileChangeKind,
    /// Status in the working tree.
    pub worktree_status: FileChangeKind,
    /// `true` if this entry represents an unmerged conflict (`u` record).
    pub unmerged: bool,
}

/// Complete parsed output of `git status --porcelain=v2 --branch`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PorcelainStatus {
    /// Branch and ahead/behind tracking metadata.
    pub branch: BranchStatus,
    /// Changed, unmerged, untracked, and ignored file records.
    pub entries: Vec<StatusEntry>,
}

/// Parses `git status --porcelain=v2 --branch` output into a [`PorcelainStatus`].
#[must_use]
pub fn parse_porcelain_v2(output: &str) -> PorcelainStatus {
    let mut status = PorcelainStatus::default();

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("# ") {
            parse_branch_header_line(rest, &mut status.branch);
        } else if let Some(rest) = line.strip_prefix("1 ") {
            if let Some(entry) = parse_ordinary_entry(rest) {
                status.entries.push(entry);
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            if let Some(entry) = parse_rename_copy_entry(rest) {
                status.entries.push(entry);
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            if let Some(entry) = parse_unmerged_entry(rest) {
                status.entries.push(entry);
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            status.entries.push(StatusEntry {
                path: path.to_owned(),
                orig_path: None,
                index_status: FileChangeKind::Untracked,
                worktree_status: FileChangeKind::Untracked,
                unmerged: false,
            });
        } else if let Some(path) = line.strip_prefix("! ") {
            status.entries.push(StatusEntry {
                path: path.to_owned(),
                orig_path: None,
                index_status: FileChangeKind::Ignored,
                worktree_status: FileChangeKind::Ignored,
                unmerged: false,
            });
        }
    }

    status
}

fn parse_branch_header_line(rest: &str, branch: &mut BranchStatus) {
    if let Some(oid) = rest.strip_prefix("branch.oid ") {
        branch.oid = if oid == "(initial)" {
            None
        } else {
            Some(oid.to_owned())
        };
    } else if let Some(head) = rest.strip_prefix("branch.head ") {
        if head == "(detached)" {
            branch.detached = true;
            branch.head = None;
        } else {
            branch.detached = false;
            branch.head = Some(head.to_owned());
        }
    } else if let Some(upstream) = rest.strip_prefix("branch.upstream ") {
        branch.upstream = Some(upstream.to_owned());
    } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
        let mut parts = ab.split_whitespace();
        if let Some(ahead_tok) = parts.next()
            && let Some(num) = ahead_tok.strip_prefix('+')
            && let Ok(parsed) = num.parse::<u32>()
        {
            branch.ahead = parsed;
        }
        if let Some(behind_tok) = parts.next()
            && let Some(num) = behind_tok.strip_prefix('-')
            && let Ok(parsed) = num.parse::<u32>()
        {
            branch.behind = parsed;
        }
    }
}

fn parse_xy_pair(xy: &str) -> (FileChangeKind, FileChangeKind) {
    let mut chars = xy.chars();
    let x = chars
        .next()
        .map_or(FileChangeKind::Unmodified, FileChangeKind::from_xy_char);
    let y = chars
        .next()
        .map_or(FileChangeKind::Unmodified, FileChangeKind::from_xy_char);
    (x, y)
}

fn parse_ordinary_entry(rest: &str) -> Option<StatusEntry> {
    // Format after `1 `: `<XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
    let mut fields = rest.splitn(8, ' ');
    let xy = fields.next()?;
    let _sub = fields.next()?;
    let _mh = fields.next()?;
    let _mi = fields.next()?;
    let _mw = fields.next()?;
    let _hh = fields.next()?;
    let _hi = fields.next()?;
    let path = fields.next()?;
    let (index_status, worktree_status) = parse_xy_pair(xy);
    Some(StatusEntry {
        path: path.to_owned(),
        orig_path: None,
        index_status,
        worktree_status,
        unmerged: false,
    })
}

fn parse_rename_copy_entry(rest: &str) -> Option<StatusEntry> {
    // Format after `2 `: `<XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\t<origPath>`
    let mut fields = rest.splitn(9, ' ');
    let xy = fields.next()?;
    let _sub = fields.next()?;
    let _mh = fields.next()?;
    let _mi = fields.next()?;
    let _mw = fields.next()?;
    let _hh = fields.next()?;
    let _hi = fields.next()?;
    let _score = fields.next()?;
    let path_pair = fields.next()?;
    let (path, orig_path) = match path_pair.split_once('\t') {
        Some((new_path, old_path)) => (new_path.to_owned(), Some(old_path.to_owned())),
        None => (path_pair.to_owned(), None),
    };
    let (index_status, worktree_status) = parse_xy_pair(xy);
    Some(StatusEntry {
        path,
        orig_path,
        index_status,
        worktree_status,
        unmerged: false,
    })
}

fn parse_unmerged_entry(rest: &str) -> Option<StatusEntry> {
    // Format after `u `: `<XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
    let mut fields = rest.splitn(10, ' ');
    let xy = fields.next()?;
    for _ in 0..8 {
        let _ = fields.next()?;
    }
    let path = fields.next()?;
    let (index_status, worktree_status) = parse_xy_pair(xy);
    Some(StatusEntry {
        path: path.to_owned(),
        orig_path: None,
        index_status,
        worktree_status,
        unmerged: true,
    })
}

/// Metadata for a single Git worktree, enabling 1:1 Git Worktree ↔ Workspace binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    /// Filesystem root path of the worktree.
    pub path: PathBuf,
    /// `HEAD` commit OID checked out in this worktree, if any.
    pub head_oid: Option<String>,
    /// Full branch ref (for example `"refs/heads/main"`), or `None` if detached/bare.
    pub branch: Option<String>,
    /// `true` if this entry is a bare repository.
    pub is_bare: bool,
    /// `true` if this worktree is in detached `HEAD` state.
    pub is_detached: bool,
    /// `true` if the worktree is locked against pruning.
    pub is_locked: bool,
    /// Optional lock reason message.
    pub lock_reason: Option<String>,
    /// `true` if the worktree directory is missing/prunable.
    pub is_prunable: bool,
    /// Optional prunable reason message.
    pub prunable_reason: Option<String>,
    /// `true` for the primary (main) worktree.
    pub is_main: bool,
}

impl WorktreeInfo {
    /// Returns the short branch name with the `refs/heads/` prefix stripped, if attached.
    #[must_use]
    pub fn short_branch(&self) -> Option<&str> {
        self.branch
            .as_deref()
            .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b))
    }
}

/// Parses `git worktree list --porcelain` output into a list of [`WorktreeInfo`] records.
#[must_use]
pub fn parse_worktree_list(output: &str) -> Vec<WorktreeInfo> {
    let mut worktrees = Vec::new();
    let mut current: Option<WorktreeInfo> = None;

    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if let Some(wt) = current.take() {
                worktrees.push(wt);
            }
            continue;
        }

        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                worktrees.push(wt);
            }
            let is_main = worktrees.is_empty();
            current = Some(WorktreeInfo {
                path: PathBuf::from(path),
                head_oid: None,
                branch: None,
                is_bare: false,
                is_detached: false,
                is_locked: false,
                lock_reason: None,
                is_prunable: false,
                prunable_reason: None,
                is_main,
            });
            continue;
        }

        let Some(wt) = current.as_mut() else {
            continue;
        };

        if let Some(oid) = line.strip_prefix("HEAD ") {
            wt.head_oid = Some(oid.to_owned());
        } else if let Some(branch) = line.strip_prefix("branch ") {
            wt.branch = Some(branch.to_owned());
        } else if line == "bare" {
            wt.is_bare = true;
        } else if line == "detached" {
            wt.is_detached = true;
        } else if line == "locked" {
            wt.is_locked = true;
        } else if let Some(reason) = line.strip_prefix("locked ") {
            wt.is_locked = true;
            wt.lock_reason = Some(reason.to_owned());
        } else if line == "prunable" {
            wt.is_prunable = true;
        } else if let Some(reason) = line.strip_prefix("prunable ") {
            wt.is_prunable = true;
            wt.prunable_reason = Some(reason.to_owned());
        }
    }

    if let Some(wt) = current {
        worktrees.push(wt);
    }

    worktrees
}

/// A parsed entry from `git stash list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    /// Numeric stash index (`0` for `stash@{0}`).
    pub index: usize,
    /// Full reflog selector (`stash@{0}`).
    pub selector: String,
    /// Commit OID of the stash entry when available (from `--format=%gd%x00%H%x00%gs`).
    pub oid: Option<String>,
    /// Source branch name extracted from `WIP on <branch>:` or `On <branch>:`, if present.
    pub branch: Option<String>,
    /// Stash summary message.
    pub message: String,
}

/// Parses either NUL-delimited (`git stash list --format=%gd%x00%H%x00%gs`) or standard
/// `git stash list` output into [`StashEntry`] records.
#[must_use]
pub fn parse_stash_list(output: &str) -> Vec<StashEntry> {
    let mut entries = Vec::new();

    for (fallback_idx, raw_line) in output.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }

        let (selector, oid, summary) = if line.contains('\0') {
            let mut parts = line.splitn(3, '\0');
            let sel = parts.next().unwrap_or("");
            let hash = parts.next().unwrap_or("");
            let msg = parts.next().unwrap_or("");
            let oid = if hash.is_empty() {
                None
            } else {
                Some(hash.to_owned())
            };
            (sel, oid, msg)
        } else if let Some((sel, msg)) = line.split_once(": ") {
            (sel, None, msg)
        } else {
            continue;
        };

        let index = parse_stash_selector_index(selector).unwrap_or(fallback_idx);
        let (branch, message) = extract_stash_branch_and_message(summary);

        entries.push(StashEntry {
            index,
            selector: selector.to_owned(),
            oid,
            branch,
            message,
        });
    }

    entries
}

fn parse_stash_selector_index(selector: &str) -> Option<usize> {
    let inner = selector.strip_prefix("stash@{")?.strip_suffix('}')?;
    inner.parse::<usize>().ok()
}

fn extract_stash_branch_and_message(summary: &str) -> (Option<String>, String) {
    for prefix in ["WIP on ", "On "] {
        if let Some(after_prefix) = summary.strip_prefix(prefix)
            && let Some((branch, msg)) = after_prefix.split_once(": ")
        {
            return (Some(branch.to_owned()), msg.to_owned());
        }
    }
    (None, summary.to_owned())
}

fn redact_args(args: &[String]) -> Vec<String> {
    args.iter().map(|arg| redact_url_credentials(arg)).collect()
}

pub(crate) fn redact_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_sep) = rest.find("://") {
        let after_scheme_idx = scheme_sep + 3;
        out.push_str(&rest[..after_scheme_idx]);
        rest = &rest[after_scheme_idx..];

        let authority_end = rest
            .find(|c: char| {
                matches!(c, '/' | '?' | '#' | '\'' | '"' | '<' | '>' | ')') || c.is_whitespace()
            })
            .unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if let Some(at_pos) = authority.rfind('@') {
            out.push_str("[REDACTED]@");
            out.push_str(&authority[at_pos + 1..]);
        } else {
            out.push_str(authority);
        }
        rest = &rest[authority_end..];
    }
    out.push_str(rest);
    out
}
