//! Local Git engine for Ecclesia Editor.
//!
//! Provides real-time Histogram gutter diffing, minimal `git apply --cached --unidiff-zero`
//! patch synthesis, 3-way `merge`/`diff3` conflict parsing and resolution, a deterministic
//! commit-graph metro-lane layout engine, interactive rebase planning, Conventional Commits
//! validation, and a trust-hardened Git CLI runner.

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
}
