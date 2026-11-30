//! Multi-forge provider metadata, Git remote URL parsing, `~/.ssh/config` alias
//! resolution, and [`NetGate`]-enforced API endpoint builders.

use bitflags::bitflags;
use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use url::Url;

/// Supported Git hosting forge types (public SaaS and self-hosted enterprise instances).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ForgeKind {
    /// GitHub.com and GitHub Enterprise Server (GHES).
    GitHub,
    /// GitLab.com and self-hosted GitLab instances.
    GitLab,
    /// Self-hosted Gitea instances.
    Gitea,
    /// Codeberg.org and self-hosted Forgejo instances.
    Forgejo,
    /// Atlassian Bitbucket Cloud (`bitbucket.org`).
    BitbucketCloud,
    /// Self-hosted Atlassian Bitbucket Data Center / Server.
    BitbucketDataCenter,
    /// Plain Git remote without forge-specific REST API integration.
    GenericGit,
}

bitflags! {
    /// Feature capability flags advertised by a [`ForgeKind`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct ForgeCapabilities: u32 {
        /// Supports pull requests or merge requests.
        const PULL_REQUESTS     = 1 << 0;
        /// Supports draft / WIP pull or merge requests.
        const DRAFT_PRS         = 1 << 1;
        /// Supports inline suggested code change blocks in review comments.
        const SUGGESTED_CHANGES = 1 << 2;
        /// Supports native issue tracking.
        const ISSUES            = 1 << 3;
        /// Supports issue/PR milestones.
        const MILESTONES        = 1 << 4;
        /// Supports CI/CD pipeline or workflow runs.
        const CI_PIPELINES      = 1 << 5;
        /// Supports streaming CI job logs.
        const CI_LOG_STREAMING  = 1 << 6;
        /// Supports OAuth 2.0 Device Authorization Grant flow.
        const OAUTH_DEVICE_FLOW = 1 << 7;
        /// Supports OAuth 2.0 Authorization Code flow with PKCE.
        const OAUTH_PKCE        = 1 << 8;
        /// Supports programmatic repository creation.
        const REPO_CREATION     = 1 << 9;
        /// Supports programmatic SSH public key upload.
        const SSH_KEY_UPLOAD    = 1 << 10;
    }
}

impl Serialize for ForgeCapabilities {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u32(self.bits())
    }
}

impl<'de> Deserialize<'de> for ForgeCapabilities {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let bits = u32::deserialize(deserializer)?;
        Ok(Self::from_bits_truncate(bits))
    }
}

impl ForgeKind {
    /// Returns the capability bitmask supported by this forge kind.
    #[must_use]
    pub const fn capabilities(self) -> ForgeCapabilities {
        match self {
            Self::GitHub => ForgeCapabilities::from_bits_truncate(
                ForgeCapabilities::PULL_REQUESTS.bits()
                    | ForgeCapabilities::DRAFT_PRS.bits()
                    | ForgeCapabilities::SUGGESTED_CHANGES.bits()
                    | ForgeCapabilities::ISSUES.bits()
                    | ForgeCapabilities::MILESTONES.bits()
                    | ForgeCapabilities::CI_PIPELINES.bits()
                    | ForgeCapabilities::CI_LOG_STREAMING.bits()
                    | ForgeCapabilities::OAUTH_DEVICE_FLOW.bits()
                    | ForgeCapabilities::OAUTH_PKCE.bits()
                    | ForgeCapabilities::REPO_CREATION.bits()
                    | ForgeCapabilities::SSH_KEY_UPLOAD.bits(),
            ),
            Self::GitLab => ForgeCapabilities::from_bits_truncate(
                ForgeCapabilities::PULL_REQUESTS.bits()
                    | ForgeCapabilities::DRAFT_PRS.bits()
                    | ForgeCapabilities::SUGGESTED_CHANGES.bits()
                    | ForgeCapabilities::ISSUES.bits()
                    | ForgeCapabilities::MILESTONES.bits()
                    | ForgeCapabilities::CI_PIPELINES.bits()
                    | ForgeCapabilities::CI_LOG_STREAMING.bits()
                    | ForgeCapabilities::OAUTH_PKCE.bits()
                    | ForgeCapabilities::REPO_CREATION.bits()
                    | ForgeCapabilities::SSH_KEY_UPLOAD.bits(),
            ),
            Self::Gitea | Self::Forgejo => ForgeCapabilities::from_bits_truncate(
                ForgeCapabilities::PULL_REQUESTS.bits()
                    | ForgeCapabilities::DRAFT_PRS.bits()
                    | ForgeCapabilities::ISSUES.bits()
                    | ForgeCapabilities::MILESTONES.bits()
                    | ForgeCapabilities::CI_PIPELINES.bits()
                    | ForgeCapabilities::OAUTH_PKCE.bits()
                    | ForgeCapabilities::REPO_CREATION.bits()
                    | ForgeCapabilities::SSH_KEY_UPLOAD.bits(),
            ),
            Self::BitbucketCloud => ForgeCapabilities::from_bits_truncate(
                ForgeCapabilities::PULL_REQUESTS.bits()
                    | ForgeCapabilities::DRAFT_PRS.bits()
                    | ForgeCapabilities::ISSUES.bits()
                    | ForgeCapabilities::CI_PIPELINES.bits()
                    | ForgeCapabilities::OAUTH_PKCE.bits()
                    | ForgeCapabilities::REPO_CREATION.bits()
                    | ForgeCapabilities::SSH_KEY_UPLOAD.bits(),
            ),
            Self::BitbucketDataCenter => ForgeCapabilities::from_bits_truncate(
                ForgeCapabilities::PULL_REQUESTS.bits()
                    | ForgeCapabilities::DRAFT_PRS.bits()
                    | ForgeCapabilities::REPO_CREATION.bits()
                    | ForgeCapabilities::SSH_KEY_UPLOAD.bits(),
            ),
            Self::GenericGit => ForgeCapabilities::empty(),
        }
    }

    /// Infers a [`ForgeKind`] from a resolved host name.
    #[must_use]
    pub fn detect_from_host(host: &str) -> Self {
        let lower = host.to_ascii_lowercase();
        if lower == "github.com" || lower.ends_with(".github.com") {
            Self::GitHub
        } else if lower == "gitlab.com" || lower.ends_with(".gitlab.com") {
            Self::GitLab
        } else if lower == "bitbucket.org" || lower.ends_with(".bitbucket.org") {
            Self::BitbucketCloud
        } else if lower == "codeberg.org" || lower.contains("forgejo") {
            Self::Forgejo
        } else if lower.contains("gitea") {
            Self::Gitea
        } else if lower.contains("gitlab") {
            Self::GitLab
        } else if lower.contains("github") {
            Self::GitHub
        } else if lower.contains("bitbucket") {
            Self::BitbucketDataCenter
        } else {
            Self::GenericGit
        }
    }

    /// Returns the auditable [`NetGate`] purpose tag for requests to this forge.
    #[must_use]
    pub const fn net_purpose(self) -> &'static str {
        match self {
            Self::GitHub => "forge:github",
            Self::GitLab => "forge:gitlab",
            Self::Gitea => "forge:gitea",
            Self::Forgejo => "forge:forgejo",
            Self::BitbucketCloud => "forge:bitbucket-cloud",
            Self::BitbucketDataCenter => "forge:bitbucket-dc",
            Self::GenericGit => "forge:generic-git",
        }
    }

    /// Returns the remote Git refspec used to fetch pull/merge request `number` for local checkout.
    #[must_use]
    pub fn pr_checkout_refspec(self, number: u64) -> Option<String> {
        match self {
            Self::GitHub | Self::Gitea | Self::Forgejo => Some(format!("refs/pull/{number}/head")),
            Self::GitLab => Some(format!("refs/merge-requests/{number}/head")),
            Self::BitbucketDataCenter => Some(format!("refs/pull-requests/{number}/from")),
            Self::BitbucketCloud | Self::GenericGit => None,
        }
    }

    /// Returns a full `<remote_ref>:refs/heads/<local_branch>` fetch refspec for checking out
    /// pull/merge request `number` into `local_branch`.
    #[must_use]
    pub fn pr_local_branch_refspec(self, number: u64, local_branch: &str) -> Option<String> {
        let remote_ref = self.pr_checkout_refspec(number)?;
        let branch = local_branch.trim().trim_start_matches("refs/heads/");
        if branch.is_empty() {
            return None;
        }
        Some(format!("{remote_ref}:refs/heads/{branch}"))
    }
}

/// Transport scheme parsed from a Git remote URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RemoteScheme {
    /// HTTPS transport (`https://...`).
    Https,
    /// Cleartext HTTP transport (`http://...`, e.g., local loopback self-hosted forge).
    Http,
    /// SSH transport (`ssh://...` or SCP-like `git@host:owner/repo.git`).
    Ssh,
    /// Unauthenticated Git daemon protocol (`git://...`).
    Git,
    /// Local filesystem URL (`file://...`).
    File,
}

/// Parsed and normalized Git remote repository specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSpec {
    /// Resolved host name (expanded through `~/.ssh/config` `HostName` when applicable).
    pub host: String,
    /// Original host token as written in the Git remote URL prior to SSH alias resolution.
    pub raw_host: String,
    /// Optional explicit port number (from URL or resolved SSH config `Port`).
    pub port: Option<u16>,
    /// Top-level owner, user, organization, or project key.
    pub owner: String,
    /// Intermediate subgroup path segments (used by GitLab nested groups).
    pub subgroups: Vec<String>,
    /// Repository name with any trailing `.git` suffix stripped.
    pub repo: String,
    /// Transport scheme of the remote URL.
    pub scheme: RemoteScheme,
}

impl RemoteSpec {
    /// Returns the full namespace path (`owner` or `owner/sub1/sub2`).
    #[must_use]
    pub fn full_namespace(&self) -> String {
        if self.subgroups.is_empty() {
            self.owner.clone()
        } else {
            format!("{}/{}", self.owner, self.subgroups.join("/"))
        }
    }

    /// Returns the full repository path (`owner/repo` or `owner/sub1/sub2/repo`).
    #[must_use]
    pub fn full_path(&self) -> String {
        format!("{}/{}", self.full_namespace(), self.repo)
    }

    /// Returns the URL-percent-encoded repository path (replacing `/` with `%2F`) required by
    /// GitLab REST API v4 project endpoints.
    #[must_use]
    pub fn url_encoded_path(&self) -> String {
        percent_encode_path_segment(&self.full_path())
    }
}

/// A parsed `Host` stanza from OpenSSH `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConfigAlias {
    /// One or more `Host` patterns (supporting `*`, `?`, and `!` negation).
    pub patterns: Vec<String>,
    /// Optional `HostName` target.
    pub host_name: Option<String>,
    /// Optional `User` login name.
    pub user: Option<String>,
    /// Optional `Port` number.
    pub port: Option<u16>,
    /// Optional `IdentityFile` key path.
    pub identity_file: Option<String>,
    /// Whether `IdentitiesOnly yes` was specified.
    pub identities_only: bool,
}

impl SshConfigAlias {
    /// Returns `true` if `host` matches this `Host` stanza's OpenSSH pattern list.
    #[must_use]
    pub fn matches_host(&self, host: &str) -> bool {
        let mut matched_positive = false;
        for pattern in &self.patterns {
            if let Some(negated) = pattern.strip_prefix('!') {
                if wildcard_match_ci(negated, host) {
                    return false;
                }
            } else if wildcard_match_ci(pattern, host) {
                matched_positive = true;
            }
        }
        matched_positive
    }
}

/// Errors produced by forge remote parsing or endpoint construction.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ForgeError {
    /// The Git remote URL was malformed or did not contain `owner/repo` segments.
    #[error("invalid Git remote URL: {0}")]
    InvalidRemoteUrl(String),
    /// The forge does not support the requested API capability.
    #[error("forge `{forge:?}` does not support capability `{capability}`")]
    UnsupportedCapability {
        /// The forge kind lacking support.
        forge: ForgeKind,
        /// Human-readable capability name.
        capability: &'static str,
    },
    /// [`NetGate`] rejected the constructed URL (Offline Mode, invalid URL, or allowlist).
    #[error(transparent)]
    NetGate(#[from] NetGateError),
}

/// Parses OpenSSH `~/.ssh/config` content into [`SshConfigAlias`] entries.
///
/// Recognizes `Host`, `HostName`, `User`, `Port`, `IdentityFile`, and `IdentitiesOnly`
/// directives, ignoring `#` comments and unsupported directives.
#[must_use]
pub fn parse_ssh_config(content: &str) -> Vec<SshConfigAlias> {
    let mut aliases = Vec::new();
    let mut current: Option<SshConfigAlias> = None;

    for raw_line in content.lines() {
        let line = strip_ssh_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }

        let Some((keyword, value)) = split_ssh_directive(line) else {
            continue;
        };

        if keyword.eq_ignore_ascii_case("host") {
            if let Some(alias) = current.take() {
                aliases.push(alias);
            }
            let patterns: Vec<String> = split_ssh_tokens(value);
            if !patterns.is_empty() {
                current = Some(SshConfigAlias {
                    patterns,
                    host_name: None,
                    user: None,
                    port: None,
                    identity_file: None,
                    identities_only: false,
                });
            }
            continue;
        }

        // OpenSSH `Match` terminates a preceding `Host` stanza for simple alias parsing.
        if keyword.eq_ignore_ascii_case("match") {
            if let Some(alias) = current.take() {
                aliases.push(alias);
            }
            continue;
        }

        let Some(alias) = current.as_mut() else {
            continue;
        };

        let unquoted = unquote_ssh_value(value);
        if keyword.eq_ignore_ascii_case("hostname") {
            if alias.host_name.is_none() && !unquoted.is_empty() {
                alias.host_name = Some(unquoted.to_owned());
            }
        } else if keyword.eq_ignore_ascii_case("user") {
            if alias.user.is_none() && !unquoted.is_empty() {
                alias.user = Some(unquoted.to_owned());
            }
        } else if keyword.eq_ignore_ascii_case("port") {
            if alias.port.is_none()
                && let Ok(port) = unquoted.parse::<u16>()
            {
                alias.port = Some(port);
            }
        } else if keyword.eq_ignore_ascii_case("identityfile") {
            if alias.identity_file.is_none() && !unquoted.is_empty() {
                alias.identity_file = Some(unquoted.to_owned());
            }
        } else if keyword.eq_ignore_ascii_case("identitiesonly") {
            alias.identities_only = unquoted.eq_ignore_ascii_case("yes");
        }
    }

    if let Some(alias) = current {
        aliases.push(alias);
    }

    aliases
}

/// Parses a Git remote URL (HTTPS, HTTP, `ssh://`, `git://`, `file://`, or SCP-like
/// `git@host:org/sub/repo.git`) and expands SSH `Host` aliases via `ssh_aliases`.
pub fn parse_git_remote_url(
    raw_url: &str,
    ssh_aliases: &[SshConfigAlias],
) -> Result<RemoteSpec, ForgeError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(ForgeError::InvalidRemoteUrl("empty remote URL".to_owned()));
    }
    let safe_url = redact_remote_url(trimmed);

    if let Some((scheme_str, after_scheme)) = trimmed.split_once("://") {
        let parsed = Url::parse(trimmed)
            .map_err(|e| ForgeError::InvalidRemoteUrl(format!("{safe_url}: {e}")))?;
        let scheme = match scheme_str.to_ascii_lowercase().as_str() {
            "https" => RemoteScheme::Https,
            "http" => RemoteScheme::Http,
            "ssh" => RemoteScheme::Ssh,
            "git" => RemoteScheme::Git,
            "file" => RemoteScheme::File,
            other => {
                return Err(ForgeError::InvalidRemoteUrl(format!(
                    "unsupported remote scheme `{other}`"
                )));
            }
        };

        let raw_host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| ForgeError::InvalidRemoteUrl(format!("missing host in `{safe_url}`")))?
            .to_owned();

        // Validate raw path before `Url::parse` dot-segment normalization can collapse `..` or `.`.
        if let Some(slash_pos) = after_scheme.find('/') {
            let raw_path_tail = &after_scheme[slash_pos..];
            if raw_path_tail.contains(['?', '#', '%', '@', '\\'])
                || raw_path_tail
                    .split('/')
                    .any(|seg| seg == "." || seg == "..")
            {
                return Err(ForgeError::InvalidRemoteUrl(format!(
                    "invalid repository path segment in `{safe_url}`"
                )));
            }
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(ForgeError::InvalidRemoteUrl(format!(
                "remote URL `{safe_url}` must not contain query or fragment components"
            )));
        }

        let (host, resolved_port) = if scheme == RemoteScheme::Ssh {
            resolve_ssh_host_and_port(&raw_host, parsed.port(), ssh_aliases)
        } else {
            (raw_host.clone(), parsed.port())
        };

        let (owner, subgroups, repo) = parse_repo_path(parsed.path(), &safe_url)?;
        return Ok(RemoteSpec {
            host,
            raw_host,
            port: resolved_port,
            owner,
            subgroups,
            repo,
            scheme,
        });
    }

    // SCP-like SSH syntax: `[user@]host:path/to/repo[.git]`
    if let Some((host_part, path_part)) = trimmed.split_once(':') {
        // Avoid misinterpreting Windows drive paths like `C:\repo` as SCP hosts.
        if host_part.len() == 1 && host_part.as_bytes()[0].is_ascii_alphabetic() {
            return Err(ForgeError::InvalidRemoteUrl(format!(
                "local Windows path `{safe_url}` is not a remote URL"
            )));
        }

        let raw_host = match host_part.rsplit_once('@') {
            Some((_, h)) => h,
            None => host_part,
        }
        .trim();

        if raw_host.is_empty() || raw_host.contains('/') || raw_host.contains('\\') {
            return Err(ForgeError::InvalidRemoteUrl(format!(
                "invalid SCP host in `{safe_url}`"
            )));
        }

        let (host, port) = resolve_ssh_host_and_port(raw_host, None, ssh_aliases);
        let (owner, subgroups, repo) = parse_repo_path(path_part, &safe_url)?;

        return Ok(RemoteSpec {
            host,
            raw_host: raw_host.to_owned(),
            port,
            owner,
            subgroups,
            repo,
            scheme: RemoteScheme::Ssh,
        });
    }

    Err(ForgeError::InvalidRemoteUrl(format!(
        "unrecognized Git remote URL `{safe_url}`"
    )))
}

/// Configured forge instance used to construct [`NetGate`]-validated REST API endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeInstance {
    /// Forge implementation kind.
    pub kind: ForgeKind,
    /// Web origin of the forge (for example `"https://github.com"` or `"https://git.corp.internal:8443"`).
    pub origin: String,
}

impl ForgeInstance {
    /// Creates a new [`ForgeInstance`] with an explicit [`ForgeKind`] and origin URL.
    #[must_use]
    pub fn new(kind: ForgeKind, origin: impl Into<String>) -> Self {
        Self {
            kind,
            origin: origin.into().trim_end_matches('/').to_owned(),
        }
    }

    /// Infers a [`ForgeInstance`] from a parsed [`RemoteSpec`], using `kind_override` if supplied
    /// or [`ForgeKind::detect_from_host`] otherwise.
    #[must_use]
    pub fn from_remote(remote: &RemoteSpec, kind_override: Option<ForgeKind>) -> Self {
        let kind = kind_override.unwrap_or_else(|| ForgeKind::detect_from_host(&remote.host));
        let web_scheme = match remote.scheme {
            RemoteScheme::Http => "http",
            _ => "https",
        };
        let include_port = match (remote.scheme, remote.port) {
            (RemoteScheme::Https, Some(443)) | (RemoteScheme::Http, Some(80)) => None,
            (RemoteScheme::Ssh | RemoteScheme::Git | RemoteScheme::File, _) => None,
            (_, port) => port,
        };
        let origin = match include_port {
            Some(port) => format!("{web_scheme}://{}:{port}", remote.host),
            None => format!("{web_scheme}://{}", remote.host),
        };
        Self { kind, origin }
    }

    /// Computes and validates the REST API base URL through [`NetGate::check_url`].
    pub fn api_base_url(&self, gate: &NetGate) -> Result<Url, ForgeError> {
        let raw = self.raw_api_base_url()?;
        Ok(gate.check_url(&raw, self.kind.net_purpose(), None)?)
    }

    /// Builds and validates the pull/merge requests collection endpoint through [`NetGate::check_url`].
    pub fn pull_requests_url(
        &self,
        remote: &RemoteSpec,
        gate: &NetGate,
    ) -> Result<Url, ForgeError> {
        let raw = self.raw_pull_requests_url(remote)?;
        Ok(gate.check_url(&raw, self.kind.net_purpose(), None)?)
    }

    /// Builds and validates the endpoint for a single pull/merge request `number` through
    /// [`NetGate::check_url`].
    pub fn pull_request_url(
        &self,
        remote: &RemoteSpec,
        number: u64,
        gate: &NetGate,
    ) -> Result<Url, ForgeError> {
        let collection = self.raw_pull_requests_url(remote)?;
        let raw = format!("{}/{}", collection.trim_end_matches('/'), number);
        Ok(gate.check_url(&raw, self.kind.net_purpose(), None)?)
    }

    fn raw_pull_requests_url(&self, remote: &RemoteSpec) -> Result<String, ForgeError> {
        let base = self.raw_api_base_url()?;
        match self.kind {
            ForgeKind::GitHub | ForgeKind::Gitea | ForgeKind::Forgejo => Ok(format!(
                "{base}/repos/{}/{}/pulls",
                remote.owner, remote.repo
            )),
            ForgeKind::GitLab => Ok(format!(
                "{base}/projects/{}/merge_requests",
                remote.url_encoded_path()
            )),
            ForgeKind::BitbucketCloud => Ok(format!(
                "{base}/repositories/{}/{}/pullrequests",
                remote.owner, remote.repo
            )),
            ForgeKind::BitbucketDataCenter => {
                let project = bitbucket_dc_project_key(remote);
                Ok(format!(
                    "{base}/projects/{project}/repos/{}/pull-requests",
                    remote.repo
                ))
            }
            ForgeKind::GenericGit => Err(ForgeError::UnsupportedCapability {
                forge: self.kind,
                capability: "pull_requests",
            }),
        }
    }

    /// Builds and validates the issues collection endpoint through [`NetGate::check_url`].
    pub fn issues_url(&self, remote: &RemoteSpec, gate: &NetGate) -> Result<Url, ForgeError> {
        let base = self.raw_api_base_url()?;
        let raw = match self.kind {
            ForgeKind::GitHub | ForgeKind::Gitea | ForgeKind::Forgejo => {
                format!("{base}/repos/{}/{}/issues", remote.owner, remote.repo)
            }
            ForgeKind::GitLab => {
                format!("{base}/projects/{}/issues", remote.url_encoded_path())
            }
            ForgeKind::BitbucketCloud => {
                format!(
                    "{base}/repositories/{}/{}/issues",
                    remote.owner, remote.repo
                )
            }
            ForgeKind::BitbucketDataCenter | ForgeKind::GenericGit => {
                return Err(ForgeError::UnsupportedCapability {
                    forge: self.kind,
                    capability: "issues",
                });
            }
        };
        Ok(gate.check_url(&raw, self.kind.net_purpose(), None)?)
    }

    /// Builds and validates the CI/CD pipeline runs endpoint through [`NetGate::check_url`].
    pub fn pipelines_url(&self, remote: &RemoteSpec, gate: &NetGate) -> Result<Url, ForgeError> {
        let base = self.raw_api_base_url()?;
        let raw = match self.kind {
            ForgeKind::GitHub => {
                format!("{base}/repos/{}/{}/actions/runs", remote.owner, remote.repo)
            }
            ForgeKind::GitLab => {
                format!("{base}/projects/{}/pipelines", remote.url_encoded_path())
            }
            ForgeKind::Gitea | ForgeKind::Forgejo => {
                format!(
                    "{base}/repos/{}/{}/actions/tasks",
                    remote.owner, remote.repo
                )
            }
            ForgeKind::BitbucketCloud => {
                format!(
                    "{base}/repositories/{}/{}/pipelines/",
                    remote.owner, remote.repo
                )
            }
            ForgeKind::BitbucketDataCenter | ForgeKind::GenericGit => {
                return Err(ForgeError::UnsupportedCapability {
                    forge: self.kind,
                    capability: "ci_pipelines",
                });
            }
        };
        Ok(gate.check_url(&raw, self.kind.net_purpose(), None)?)
    }

    /// Returns the PR/MR fetch refspec for this forge instance (for example `refs/pull/42/head`
    /// or `refs/merge-requests/42/head`).
    #[must_use]
    pub fn pr_checkout_refspec(&self, number: u64) -> Option<String> {
        self.kind.pr_checkout_refspec(number)
    }

    fn raw_api_base_url(&self) -> Result<String, ForgeError> {
        let origin = self.origin.trim_end_matches('/');
        match self.kind {
            ForgeKind::GitHub => {
                if is_github_dot_com(origin) {
                    Ok("https://api.github.com".to_owned())
                } else {
                    Ok(format!("{origin}/api/v3"))
                }
            }
            ForgeKind::GitLab => Ok(format!("{origin}/api/v4")),
            ForgeKind::Gitea | ForgeKind::Forgejo => Ok(format!("{origin}/api/v1")),
            ForgeKind::BitbucketCloud => Ok("https://api.bitbucket.org/2.0".to_owned()),
            ForgeKind::BitbucketDataCenter => Ok(format!("{origin}/rest/api/1.0")),
            ForgeKind::GenericGit => Err(ForgeError::UnsupportedCapability {
                forge: self.kind,
                capability: "rest_api",
            }),
        }
    }
}

fn is_github_dot_com(origin: &str) -> bool {
    Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("github.com")))
        .unwrap_or(false)
}

fn bitbucket_dc_project_key(remote: &RemoteSpec) -> &str {
    // Bitbucket Data Center HTTPS URLs often include `/scm/<PROJECT>/<repo>.git`.
    if remote.owner.eq_ignore_ascii_case("scm")
        && let Some(project) = remote.subgroups.first()
    {
        project.as_str()
    } else {
        remote.owner.as_str()
    }
}

fn resolve_ssh_host_and_port(
    raw_host: &str,
    explicit_port: Option<u16>,
    ssh_aliases: &[SshConfigAlias],
) -> (String, Option<u16>) {
    let mut resolved_host: Option<String> = None;
    let mut resolved_port = explicit_port;

    for alias in ssh_aliases {
        if alias.matches_host(raw_host) {
            if resolved_host.is_none()
                && let Some(ref host_name) = alias.host_name
            {
                resolved_host = Some(host_name.clone());
            }
            if resolved_port.is_none()
                && let Some(port) = alias.port
            {
                resolved_port = Some(port);
            }
        }
    }

    (
        resolved_host.unwrap_or_else(|| raw_host.to_owned()),
        resolved_port,
    )
}

fn parse_repo_path(
    raw_path: &str,
    original_url: &str,
) -> Result<(String, Vec<String>, String), ForgeError> {
    if raw_path
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '?' | '#' | '@' | '%' | '\\'))
    {
        return Err(ForgeError::InvalidRemoteUrl(format!(
            "unsafe characters in repository path of `{original_url}`"
        )));
    }

    let trimmed = raw_path.trim().trim_matches('/');
    let mut segments: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 2 {
        return Err(ForgeError::InvalidRemoteUrl(format!(
            "remote `{original_url}` must include at least owner and repository segments"
        )));
    }

    let raw_repo = segments.pop().unwrap_or("");
    validate_repo_segment(raw_repo, original_url)?;
    let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
    validate_repo_segment(repo, original_url)?;

    for &seg in &segments {
        validate_repo_segment(seg, original_url)?;
    }

    let owner = segments[0].to_owned();
    let subgroups = segments[1..].iter().map(|s| (*s).to_owned()).collect();
    Ok((owner, subgroups, repo.to_owned()))
}

fn validate_repo_segment(segment: &str, original_url: &str) -> Result<(), ForgeError> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '?' | '#' | '@' | '%' | '\\')
        })
    {
        return Err(ForgeError::InvalidRemoteUrl(format!(
            "invalid repository path segment in `{original_url}`"
        )));
    }
    Ok(())
}

fn redact_remote_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(scheme_sep) = trimmed.find("://") {
        let after_scheme = &trimmed[scheme_sep + 3..];
        let auth_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..auth_end];
        let tail = &after_scheme[auth_end..];
        let path_only = tail.split(['?', '#']).next().unwrap_or("");
        let scheme = &trimmed[..scheme_sep + 3];
        if let Some(at_pos) = authority.rfind('@') {
            return format!("{scheme}[REDACTED]@{}{path_only}", &authority[at_pos + 1..]);
        }
        return format!("{scheme}{authority}{path_only}");
    }
    if let Some((host_part, path_part)) = trimmed.split_once(':')
        && let Some(at_pos) = host_part.rfind('@')
    {
        let path_only = path_part.split(['?', '#']).next().unwrap_or("");
        return format!("[REDACTED]@{}:{path_only}", &host_part[at_pos + 1..]);
    }
    trimmed.to_owned()
}

fn percent_encode_path_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let hi = hex_nibble(byte >> 4);
            let lo = hex_nibble(byte & 0x0f);
            out.push('%');
            out.push(hi);
            out.push(lo);
        }
    }
    out
}

fn hex_nibble(nibble: u8) -> char {
    match nibble {
        0..=9 => char::from(b'0' + nibble),
        _ => char::from(b'A' + (nibble - 10)),
    }
}

fn strip_ssh_comment(line: &str) -> &str {
    let mut in_quotes = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut split_idx = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if b.is_ascii_whitespace() || b == b'=' {
            split_idx = Some(idx);
            break;
        }
    }
    let idx = split_idx?;
    let keyword = &line[..idx];
    let mut rest = line[idx..].trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        rest = after_eq.trim_start();
    }
    if keyword.is_empty() || rest.is_empty() {
        None
    } else {
        Some((keyword, rest))
    }
}

fn split_ssh_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in value.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn unquote_ssh_value(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

fn wildcard_match_ci(pattern: &str, text: &str) -> bool {
    let pat: Vec<u8> = pattern.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let txt: Vec<u8> = text.bytes().map(|b| b.to_ascii_lowercase()).collect();

    let (mut p_idx, mut t_idx) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while t_idx < txt.len() {
        if p_idx < pat.len() && (pat[p_idx] == b'?' || pat[p_idx] == txt[t_idx]) {
            p_idx += 1;
            t_idx += 1;
        } else if p_idx < pat.len() && pat[p_idx] == b'*' {
            star_idx = Some(p_idx);
            match_idx = t_idx;
            p_idx += 1;
        } else if let Some(star) = star_idx {
            p_idx = star + 1;
            match_idx += 1;
            t_idx = match_idx;
        } else {
            return false;
        }
    }

    while p_idx < pat.len() && pat[p_idx] == b'*' {
        p_idx += 1;
    }

    p_idx == pat.len()
}
