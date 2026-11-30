//! Per-workspace Git/Forge identity binding, Identity Leak Guard, and safe `GIT_SSH_COMMAND`
//! synthesis.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Per-workspace Git and Forge identity profile binding a repository to a specific account,
/// commit email, signing key, and SSH private key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityProfile {
    /// Stable local identifier for this profile (for example `"work-corp"` or `"personal"`).
    pub profile_id: String,
    /// Forge account identifier linked to this profile.
    pub forge_account_id: String,
    /// Expected Git remote host name for this profile (for example `"git.corp.example"`).
    pub forge_host: String,
    /// Expected Git `user.name`.
    pub git_user_name: String,
    /// Expected Git `user.email`.
    pub git_user_email: String,
    /// Optional GPG or SSH commit signing key identifier.
    pub signing_key: Option<String>,
    /// Optional SSH private key path used exclusively for this profile.
    pub ssh_identity_file: Option<PathBuf>,
}

/// Outcome of the Identity Leak Guard verifying a repository's effective email and remote host
/// against the workspace's bound [`IdentityProfile`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdentityGuardResult {
    /// Both the repository email and remote host match the bound workspace profile.
    Match,
    /// The repository's configured `user.email` does not match the bound profile.
    EmailMismatch {
        /// Expected email from [`IdentityProfile::git_user_email`].
        expected: String,
        /// Actual email configured in the Git repository.
        actual: String,
    },
    /// The target remote host does not match the bound profile's `forge_host`.
    HostMismatch {
        /// Expected host from [`IdentityProfile::forge_host`].
        expected: String,
        /// Actual resolved host of the Git remote.
        actual: String,
    },
    /// Both the repository email and target remote host differ from the bound profile.
    BothMismatch {
        /// Expected email from [`IdentityProfile::git_user_email`].
        expected_email: String,
        /// Actual email configured in the Git repository.
        actual_email: String,
        /// Expected host from [`IdentityProfile::forge_host`].
        expected_host: String,
        /// Actual resolved host of the Git remote.
        actual_host: String,
    },
}

impl IdentityGuardResult {
    /// Returns `true` when both email and host match and no identity leak was detected.
    #[must_use]
    pub const fn is_safe(&self) -> bool {
        matches!(self, Self::Match)
    }
}

/// Checks whether committing with `repo_user_email` or pushing to `remote_host` matches the
/// workspace's bound [`IdentityProfile`].
///
/// Comparisons are ASCII case-insensitive and trim surrounding whitespace.
#[must_use]
pub fn check_identity_guard(
    workspace_profile: &IdentityProfile,
    repo_user_email: &str,
    remote_host: &str,
) -> IdentityGuardResult {
    let expected_email = workspace_profile.git_user_email.trim();
    let actual_email = repo_user_email.trim();
    let expected_host = workspace_profile.forge_host.trim();
    let actual_host = remote_host.trim();

    let email_matches = expected_email.eq_ignore_ascii_case(actual_email);
    let host_matches = expected_host.eq_ignore_ascii_case(actual_host);

    match (email_matches, host_matches) {
        (true, true) => IdentityGuardResult::Match,
        (false, true) => IdentityGuardResult::EmailMismatch {
            expected: expected_email.to_owned(),
            actual: actual_email.to_owned(),
        },
        (true, false) => IdentityGuardResult::HostMismatch {
            expected: expected_host.to_owned(),
            actual: actual_host.to_owned(),
        },
        (false, false) => IdentityGuardResult::BothMismatch {
            expected_email: expected_email.to_owned(),
            actual_email: actual_email.to_owned(),
            expected_host: expected_host.to_owned(),
            actual_host: actual_host.to_owned(),
        },
    }
}

/// Generates a shell-safe `GIT_SSH_COMMAND` value (`ssh -i '<path>' -o IdentitiesOnly=yes`)
/// for an [`IdentityProfile`].
///
/// Returns `None` if `ssh_identity_file` is unset, empty, or contains control characters
/// (`\0`, `\n`, `\r`). Single quotes in paths are safely POSIX-escaped so spaces or shell
/// metacharacters in the key path cannot inject extra arguments.
#[must_use]
pub fn git_ssh_command_for_profile(profile: &IdentityProfile) -> Option<String> {
    let path = profile.ssh_identity_file.as_deref()?;
    let raw = path.to_str()?.trim();
    if raw.is_empty() || raw.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return None;
    }

    let escaped = raw.replace('\'', "'\\''");
    Some(format!("ssh -i '{escaped}' -o IdentitiesOnly=yes"))
}
