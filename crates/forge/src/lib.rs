//! Private and public multi-forge integration for Ecclesia Editor.
//!
//! Covers GitHub / GHES, GitLab / self-hosted GitLab (including nested subgroups),
//! Gitea / Forgejo, Bitbucket Cloud / Data Center, and Generic Git remotes. All outbound
//! API URL construction passes through [`ecclesia_net::NetGate`] to enforce Air-Gapped
//! Offline Mode and auditable network inspection without depending directly on any HTTP client.

pub mod identity;
pub mod provider;
pub mod workflows;

pub use identity::{
    IdentityGuardResult, IdentityProfile, check_identity_guard, git_ssh_command_for_profile,
};
pub use provider::{
    ForgeCapabilities, ForgeError, ForgeInstance, ForgeKind, RemoteScheme, RemoteSpec,
    SshConfigAlias, parse_git_remote_url, parse_ssh_config,
};
pub use workflows::{
    IssueReference, IssueState, IssueSummary, MergeMethod, PRIVATE_SYNC_SCHEMA_VERSION,
    PipelineRun, PipelineStatus, PrivateSyncManifest, PullRequestState, PullRequestSummary,
    ReferenceKind, ReviewComment, ReviewThread, ReviewVerdict, extract_issue_refs,
    sanitize_sync_path,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ecclesia_net::{NetGate, NetGateError, NetworkMode};
    use std::path::{Path, PathBuf};

    #[test]
    fn parse_github_gitlab_nested_subgroups_forgejo_and_bitbucket_remotes() {
        let gh = parse_git_remote_url("git@github.com:ecclesia-org/ecclesia-editor.git", &[])
            .expect("github ssh");
        assert_eq!(gh.host, "github.com");
        assert_eq!(gh.owner, "ecclesia-org");
        assert!(gh.subgroups.is_empty());
        assert_eq!(gh.repo, "ecclesia-editor");
        assert_eq!(gh.scheme, RemoteScheme::Ssh);
        assert_eq!(ForgeKind::detect_from_host(&gh.host), ForgeKind::GitHub);

        let gl = parse_git_remote_url(
            "https://gitlab.corp.example/engineering/platform/editor/core.git",
            &[],
        )
        .expect("gitlab nested subgroups");
        assert_eq!(gl.host, "gitlab.corp.example");
        assert_eq!(gl.owner, "engineering");
        assert_eq!(gl.subgroups, vec!["platform", "editor"]);
        assert_eq!(gl.repo, "core");
        assert_eq!(gl.full_path(), "engineering/platform/editor/core");
        assert_eq!(
            gl.url_encoded_path(),
            "engineering%2Fplatform%2Feditor%2Fcore"
        );
        assert_eq!(ForgeKind::detect_from_host(&gl.host), ForgeKind::GitLab);

        let fj = parse_git_remote_url("ssh://git@codeberg.org:2222/alice/notes.git", &[])
            .expect("forgejo ssh");
        assert_eq!(fj.host, "codeberg.org");
        assert_eq!(fj.port, Some(2222));
        assert_eq!(fj.owner, "alice");
        assert_eq!(fj.repo, "notes");
        assert_eq!(ForgeKind::detect_from_host(&fj.host), ForgeKind::Forgejo);

        let bb_cloud = parse_git_remote_url("https://bitbucket.org/team/app.git", &[])
            .expect("bitbucket cloud");
        assert_eq!(
            ForgeKind::detect_from_host(&bb_cloud.host),
            ForgeKind::BitbucketCloud
        );

        let bb_dc =
            parse_git_remote_url("https://bitbucket.internal.corp/scm/CORE/editor.git", &[])
                .expect("bitbucket dc");
        assert_eq!(
            ForgeKind::detect_from_host(&bb_dc.host),
            ForgeKind::BitbucketDataCenter
        );
        let online_gate = NetGate::new(NetworkMode::Online);
        let dc_instance = ForgeInstance::from_remote(&bb_dc, None);
        let dc_prs = dc_instance
            .pull_requests_url(&bb_dc, &online_gate)
            .expect("dc pr url");
        assert_eq!(
            dc_prs.as_str(),
            "https://bitbucket.internal.corp/rest/api/1.0/projects/CORE/repos/editor/pull-requests"
        );
    }

    #[test]
    fn ssh_config_parsing_and_alias_resolution() {
        let ssh_cfg = r#"
# Work GitLab alias
Host gitlab-work gl-work
    HostName git.internal.example.com
    User git
    Port 2222
    IdentityFile "~/.ssh/id_ed25519_work"
    IdentitiesOnly yes

Host *.corp.local !bastion.corp.local
    HostName gitea.corp.local
    Port 2200
"#;
        let aliases = parse_ssh_config(ssh_cfg);
        assert_eq!(aliases.len(), 2);
        assert_eq!(
            aliases[0].host_name.as_deref(),
            Some("git.internal.example.com")
        );
        assert_eq!(aliases[0].port, Some(2222));
        assert_eq!(
            aliases[0].identity_file.as_deref(),
            Some("~/.ssh/id_ed25519_work")
        );
        assert!(aliases[0].identities_only);
        assert!(aliases[1].matches_host("dev.corp.local"));
        assert!(!aliases[1].matches_host("bastion.corp.local"));

        let spec = parse_git_remote_url("git@gitlab-work:org/sub/service.git", &aliases)
            .expect("resolve ssh alias");
        assert_eq!(spec.raw_host, "gitlab-work");
        assert_eq!(spec.host, "git.internal.example.com");
        assert_eq!(spec.port, Some(2222));
        assert_eq!(spec.owner, "org");
        assert_eq!(spec.subgroups, vec!["sub"]);
        assert_eq!(spec.repo, "service");
    }

    #[test]
    fn netgate_offline_mode_enforced_on_forge_endpoints_and_refspecs() {
        let remote = parse_git_remote_url("https://github.com/ecclesia/editor.git", &[]).unwrap();
        let instance = ForgeInstance::from_remote(&remote, None);

        let offline_gate = NetGate::new(NetworkMode::Offline);
        let blocked = instance.pull_requests_url(&remote, &offline_gate);
        assert!(matches!(
            blocked,
            Err(ForgeError::NetGate(NetGateError::BlockedOffline { .. }))
        ));

        let online_gate = NetGate::new(NetworkMode::Online);
        let pr_url = instance
            .pull_request_url(&remote, 42, &online_gate)
            .expect("online github pr url");
        assert_eq!(
            pr_url.as_str(),
            "https://api.github.com/repos/ecclesia/editor/pulls/42"
        );
        assert_eq!(
            instance.pr_checkout_refspec(42).as_deref(),
            Some("refs/pull/42/head")
        );

        // Self-hosted loopback Forgejo remains accessible in Offline Mode.
        let local_remote =
            parse_git_remote_url("http://127.0.0.1:3000/dev/private-notes.git", &[]).unwrap();
        let local_forge = ForgeInstance::from_remote(&local_remote, Some(ForgeKind::Forgejo));
        let local_issues = local_forge
            .issues_url(&local_remote, &offline_gate)
            .expect("loopback forge allowed offline");
        assert_eq!(
            local_issues.as_str(),
            "http://127.0.0.1:3000/api/v1/repos/dev/private-notes/issues"
        );

        // GitLab MR checkout refspec and encoded subgroup path.
        let gl_remote = parse_git_remote_url("https://gitlab.com/org/team/repo.git", &[]).unwrap();
        let gl_forge = ForgeInstance::from_remote(&gl_remote, None);
        assert_eq!(
            gl_forge.pr_checkout_refspec(17).as_deref(),
            Some("refs/merge-requests/17/head")
        );
        let gl_mr_url = gl_forge
            .pull_requests_url(&gl_remote, &online_gate)
            .expect("gitlab mr url");
        assert_eq!(
            gl_mr_url.as_str(),
            "https://gitlab.com/api/v4/projects/org%2Fteam%2Frepo/merge_requests"
        );
    }

    #[test]
    fn identity_leak_guard_and_safe_ssh_command() {
        let work_profile = IdentityProfile {
            profile_id: "work".into(),
            forge_account_id: "acct-work-1".into(),
            forge_host: "git.corp.example".into(),
            git_user_name: "Ada Lovelace".into(),
            git_user_email: "ada@corp.example".into(),
            signing_key: Some("ABCD1234".into()),
            ssh_identity_file: Some(PathBuf::from("/home/ada/.ssh/work's_key")),
        };

        assert_eq!(
            check_identity_guard(&work_profile, "ADA@corp.example", "git.corp.example"),
            IdentityGuardResult::Match
        );
        assert!(matches!(
            check_identity_guard(&work_profile, "ada@personal.org", "git.corp.example"),
            IdentityGuardResult::EmailMismatch { .. }
        ));
        assert!(matches!(
            check_identity_guard(&work_profile, "ada@corp.example", "github.com"),
            IdentityGuardResult::HostMismatch { .. }
        ));
        assert!(matches!(
            check_identity_guard(&work_profile, "ada@personal.org", "github.com"),
            IdentityGuardResult::BothMismatch { .. }
        ));

        let ssh_cmd =
            git_ssh_command_for_profile(&work_profile).expect("should synthesize ssh command");
        assert_eq!(
            ssh_cmd,
            "ssh -i '/home/ada/.ssh/work'\\''s_key' -o IdentitiesOnly=yes"
        );
    }

    #[test]
    fn offline_issue_and_mr_reference_extraction() {
        let text =
            "Fixes #123, closes (#456), relates to !45 and (!78). Ignore #123abc, foo#99, and #0.";
        let refs = extract_issue_refs(text);
        assert_eq!(refs.len(), 4);
        assert_eq!(refs[0].kind, ReferenceKind::IssueOrPr);
        assert_eq!(refs[0].number, 123);
        assert_eq!(refs[0].raw, "#123");
        assert_eq!(refs[1].number, 456);
        assert_eq!(refs[2].kind, ReferenceKind::MergeRequest);
        assert_eq!(refs[2].number, 45);
        assert_eq!(refs[2].raw, "!45");
        assert_eq!(refs[3].kind, ReferenceKind::MergeRequest);
        assert_eq!(refs[3].number, 78);
    }

    #[test]
    fn private_sync_manifest_sanitizes_paths_and_filters_encrypted_notes() {
        let home = Path::new("C:\\Users\\ada");
        let workspace = Path::new("C:\\Users\\ada\\dev\\project");

        assert_eq!(
            sanitize_sync_path(
                Path::new("C:\\Users\\ada\\dev\\project\\notes\\arch.note.enc"),
                Some(home),
                Some(workspace),
            ),
            "$WORKSPACE_ROOT/notes/arch.note.enc"
        );
        assert_eq!(
            sanitize_sync_path(
                Path::new("C:\\Users\\ada\\.config\\ecclesia\\settings.json"),
                Some(home),
                Some(workspace),
            ),
            "$HOME/.config/ecclesia/settings.json"
        );

        let candidates = vec![
            PathBuf::from("C:\\Users\\ada\\dev\\project\\notes\\b.note.enc"),
            PathBuf::from("C:\\Users\\ada\\dev\\project\\notes\\plaintext.md"),
            PathBuf::from("C:\\Users\\ada\\dev\\project\\notes\\a.note.enc"),
        ];
        let mut manifest =
            PrivateSyncManifest::collect_encrypted_notes(&candidates, Some(home), Some(workspace));
        manifest.add_settings_file(
            Path::new("C:\\Users\\ada\\.config\\ecclesia\\settings.json"),
            Some(home),
            Some(workspace),
        );

        assert_eq!(
            manifest.encrypted_notes,
            vec![
                "$WORKSPACE_ROOT/notes/a.note.enc",
                "$WORKSPACE_ROOT/notes/b.note.enc",
            ]
        );
        assert_eq!(
            manifest.settings_files,
            vec!["$HOME/.config/ecclesia/settings.json"]
        );

        let json = manifest.to_json_pretty().expect("serialize manifest");
        assert!(!json.contains("ada"));
        let decoded = PrivateSyncManifest::from_json(&json).expect("deserialize manifest");
        assert_eq!(decoded, manifest);
    }

    #[test]
    fn rejects_unsafe_remote_segments_redacts_creds_and_blocks_sync_traversal() {
        for bad in [
            "https://github.com/org/../evil/repo.git",
            "https://github.com/org/./repo.git",
            "https://github.com/org/repo?token=1",
            "https://github.com/org/repo#frag",
            "git@github.com:org/repo%2fadmin.git",
            "git@github.com:org/repo@evil.git",
        ] {
            assert!(
                parse_git_remote_url(bad, &[]).is_err(),
                "expected invalid remote URL for {bad}"
            );
        }

        let err = parse_git_remote_url("https://alice:ghp_secret_value@github.com/onlyowner", &[])
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            !msg.contains("ghp_secret_value"),
            "credentials leaked in ForgeError: {msg}"
        );

        let home = Path::new("C:\\Users\\ada");
        assert!(
            sanitize_sync_path(
                Path::new("C:\\Users\\ada\\..\\bob\\secret.note.enc"),
                Some(home),
                None,
            )
            .is_empty()
        );

        let mut manifest = PrivateSyncManifest::new();
        assert!(!manifest.add_encrypted_note(
            Path::new("C:\\Users\\ada\\..\\bob\\secret.note.enc"),
            Some(home),
            None,
        ));
        assert!(manifest.encrypted_notes.is_empty());

        if cfg!(any(target_os = "windows", target_os = "macos")) {
            assert_eq!(
                sanitize_sync_path(
                    Path::new("c:\\users\\ADA\\.config\\settings.json"),
                    Some(home),
                    None,
                ),
                "$HOME/.config/settings.json"
            );
        }
    }
}
