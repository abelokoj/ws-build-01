//! OpenSSH remote target parsing, multiplexed command construction, and [`NetGate`] checks.
//!
//! Command arguments built by this module intentionally preserve OpenSSH's native
//! `~/.ssh/config` lookup (never passing `-F none`), enable connection multiplexing via
//! `ControlMaster=auto` and `ControlPersist=10m`, and guard against SSH option injection.

use std::net::Ipv6Addr;

use ecclesia_net::{NetGate, NetGateError, NetworkMode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::protocol::RemoteTarget;

/// Default TCP port used for OpenSSH connections when omitted from a URI.
pub const DEFAULT_SSH_PORT: u16 = 22;

/// Errors returned while parsing SSH targets, constructing arguments, or checking [`NetGate`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SshError {
    /// Input URI did not start with `ssh://` or was structurally invalid.
    #[error("invalid SSH URI `{0}`")]
    InvalidUri(String),
    /// Hostname component was empty or contained unsafe characters.
    #[error("invalid SSH host `{0}`")]
    InvalidHost(String),
    /// Username component was empty or contained unsafe characters.
    #[error("invalid SSH user `{0}`")]
    InvalidUser(String),
    /// Port component was not a valid non-zero TCP port (`1..=65535`).
    #[error("invalid SSH port `{0}`")]
    InvalidPort(String),
    /// Workspace path component was empty or contained control characters.
    #[error("invalid remote workspace path `{0}`")]
    InvalidPath(String),
    /// A control path or `ProxyJump` value contained unsafe characters or leading `-`.
    #[error("unsafe SSH argument `{0}`")]
    UnsafeArgument(String),
    /// Outbound remote connection was rejected by [`NetGate`] (for example, Offline Mode).
    #[error(transparent)]
    Gate(#[from] NetGateError),
}

/// Parsed SSH remote workspace target (`ssh://[user@]host[:port]/path`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SshTarget {
    /// Optional SSH login username.
    pub user: Option<String>,
    /// Hostname, `~/.ssh/config` host alias, or IP address (IPv6 stored without brackets).
    pub host: String,
    /// Optional explicit TCP port.
    pub port: Option<u16>,
    /// Workspace path on the remote host.
    pub path: String,
}

impl SshTarget {
    /// Parses an `ssh://` workspace URI such as `ssh://user@host:2222/home/dev/proj`.
    pub fn parse(raw: &str) -> Result<Self, SshError> {
        let Some(rest) = raw.strip_prefix("ssh://") else {
            return Err(SshError::InvalidUri(raw.to_owned()));
        };
        if rest.is_empty() || contains_control_or_whitespace(rest) {
            return Err(SshError::InvalidUri(raw.to_owned()));
        }

        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };

        if authority.is_empty() {
            return Err(SshError::InvalidUri(raw.to_owned()));
        }

        let (user, host_port) = match authority.rsplit_once('@') {
            Some((u, hp)) => {
                validate_token(u).map_err(|()| SshError::InvalidUser(u.to_owned()))?;
                (Some(u.to_owned()), hp)
            }
            None => (None, authority),
        };

        let (host, port) = parse_host_and_port(host_port)?;
        validate_host(&host)?;
        if path.is_empty() || path.chars().any(char::is_control) {
            return Err(SshError::InvalidPath(path.to_owned()));
        }

        Ok(Self {
            user,
            host,
            port,
            path: path.to_owned(),
        })
    }

    /// Formats the target back into a canonical `ssh://` URI.
    #[must_use]
    pub fn to_uri(&self) -> String {
        let mut out = String::from("ssh://");
        if let Some(ref user) = self.user {
            out.push_str(user);
            out.push('@');
        }
        if self.host.contains(':') {
            out.push('[');
            out.push_str(&self.host);
            out.push(']');
        } else {
            out.push_str(&self.host);
        }
        if let Some(port) = self.port {
            out.push(':');
            out.push_str(&port.to_string());
        }
        if !self.path.starts_with('/') {
            out.push('/');
        }
        out.push_str(&self.path);
        out
    }

    /// Returns the SSH destination string (`user@host` or `host`).
    #[must_use]
    pub fn destination(&self) -> String {
        match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        }
    }

    /// Converts this SSH target into a [`RemoteTarget::Ssh`].
    #[must_use]
    pub fn into_remote_target(self) -> RemoteTarget {
        RemoteTarget::Ssh {
            user: self.user,
            host: self.host,
            port: self.port,
            path: self.path,
        }
    }
}

impl From<SshTarget> for RemoteTarget {
    fn from(value: SshTarget) -> Self {
        value.into_remote_target()
    }
}

/// Builds OpenSSH CLI arguments for connecting to `target` with multiplexing enabled.
///
/// Respects the user's `~/.ssh/config` (never overrides `-F`), configures `ControlMaster=auto`
/// and `ControlPersist=10m`, optionally sets `ControlPath` and `-J` (`ProxyJump`), and ends
/// with `-- <destination>` to prevent hostnames from being parsed as SSH flags.
pub fn build_ssh_command_args(
    target: &SshTarget,
    control_path: Option<&str>,
    proxy_jump: Option<&str>,
) -> Result<Vec<String>, SshError> {
    if let Some(ref user) = target.user {
        validate_token(user).map_err(|()| SshError::InvalidUser(user.clone()))?;
    }
    validate_host(&target.host)?;

    let mut args = vec![
        "-o".to_owned(),
        "ControlMaster=auto".to_owned(),
        "-o".to_owned(),
        "ControlPersist=10m".to_owned(),
        "-o".to_owned(),
        "ServerAliveInterval=15".to_owned(),
        "-o".to_owned(),
        "ServerAliveCountMax=3".to_owned(),
    ];

    if let Some(cp) = control_path {
        if !is_safe_control_path(cp) {
            return Err(SshError::UnsafeArgument(cp.to_owned()));
        }
        args.push("-o".to_owned());
        args.push(format!("ControlPath={cp}"));
    }

    if let Some(jump) = proxy_jump {
        let _ = parse_proxy_jump_hops(jump)?;
        args.push("-J".to_owned());
        args.push(jump.to_owned());
    }

    if let Some(port) = target.port {
        if port == 0 {
            return Err(SshError::InvalidPort("0".to_owned()));
        }
        args.push("-p".to_owned());
        args.push(port.to_string());
    }

    args.push("--".to_owned());
    args.push(target.destination());
    Ok(args)
}

/// Builds OpenSSH CLI arguments for `target` while enforcing [`NetGate`] policy.
///
/// Validates `target` and every `proxy_jump` hop through `gate`. When `gate` is in
/// [`NetworkMode::Offline`], injects `-F none`, `-o ProxyCommand=none`, and `-o ProxyJump=none`
/// so local `~/.ssh/config` directives cannot pivot an offline loopback connection to an
/// external host.
pub fn build_ssh_command_args_with_gate(
    target: &SshTarget,
    control_path: Option<&str>,
    proxy_jump: Option<&str>,
    gate: &NetGate,
) -> Result<Vec<String>, SshError> {
    check_ssh_with_proxy_jump_allowed(target, proxy_jump, gate)?;

    if gate.mode() == NetworkMode::Offline {
        if let Some(jump) = proxy_jump {
            return Err(SshError::UnsafeArgument(format!(
                "ProxyJump `{jump}` is disabled in Offline Mode"
            )));
        }
        let mut args = vec![
            "-F".to_owned(),
            "none".to_owned(),
            "-o".to_owned(),
            "ProxyCommand=none".to_owned(),
            "-o".to_owned(),
            "ProxyJump=none".to_owned(),
        ];
        args.extend(build_ssh_command_args(target, control_path, None)?);
        return Ok(args);
    }

    build_ssh_command_args(target, control_path, proxy_jump)
}

/// Verifies with [`NetGate`] whether connecting to `target` is permitted under the active network mode.
///
/// In Air-Gapped Offline Mode, external SSH hosts are hard-rejected, while loopback SSH
/// targets (`localhost`, `127.0.0.1`, `::1`) and local WSL2/DevContainer transports remain permitted.
pub fn check_remote_allowed(target: &RemoteTarget, gate: &NetGate) -> Result<(), SshError> {
    match target {
        RemoteTarget::Ssh { host, port, .. } => {
            check_ssh_host_with_gate(host, *port, "remote:ssh", gate)
        }
        RemoteTarget::Wsl { .. } => {
            gate.check_url("http://127.0.0.1/", "remote:wsl", None)?;
            Ok(())
        }
        RemoteTarget::DevContainer { .. } => {
            gate.check_url("http://127.0.0.1/", "remote:devcontainer", None)?;
            Ok(())
        }
    }
}

/// Convenience wrapper validating an [`SshTarget`] directly against [`NetGate`].
pub fn check_ssh_allowed(target: &SshTarget, gate: &NetGate) -> Result<(), SshError> {
    let remote = target.clone().into_remote_target();
    check_remote_allowed(&remote, gate)
}

/// Validates every hop in an OpenSSH `ProxyJump` specification (`[user@]host[:port],...`)
/// against strict character rules and [`NetGate`].
pub fn check_proxy_jump_allowed(proxy_jump: &str, gate: &NetGate) -> Result<(), SshError> {
    let hops = parse_proxy_jump_hops(proxy_jump)?;
    for (host, port) in hops {
        check_ssh_host_with_gate(&host, port, "remote:ssh:proxy_jump", gate)?;
    }
    Ok(())
}

/// Validates both an [`SshTarget`] and an optional `ProxyJump` hop chain against [`NetGate`].
pub fn check_ssh_with_proxy_jump_allowed(
    target: &SshTarget,
    proxy_jump: Option<&str>,
    gate: &NetGate,
) -> Result<(), SshError> {
    check_ssh_allowed(target, gate)?;
    if let Some(jump) = proxy_jump {
        check_proxy_jump_allowed(jump, gate)?;
    }
    Ok(())
}

fn check_ssh_host_with_gate(
    host: &str,
    port: Option<u16>,
    purpose: &str,
    gate: &NetGate,
) -> Result<(), SshError> {
    validate_host(host)?;
    let formatted_host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let effective_port = port.unwrap_or(DEFAULT_SSH_PORT);
    if effective_port == 0 {
        return Err(SshError::InvalidPort("0".to_owned()));
    }
    let synthetic_url = format!("ssh://{formatted_host}:{effective_port}/");
    let parsed = gate.check_url(&synthetic_url, purpose, None)?;
    if parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(SshError::InvalidHost(host.to_owned()));
    }
    let Some(parsed_host) = parsed.host_str() else {
        return Err(SshError::InvalidHost(host.to_owned()));
    };
    let host_matches = if host.contains(':') {
        let bare = parsed_host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(parsed_host);
        match (host.parse::<Ipv6Addr>(), bare.parse::<Ipv6Addr>()) {
            (Ok(expected), Ok(actual)) => expected == actual,
            _ => false,
        }
    } else {
        parsed_host.eq_ignore_ascii_case(host)
    };
    if !host_matches {
        return Err(SshError::InvalidHost(host.to_owned()));
    }
    Ok(())
}

fn parse_host_and_port(host_port: &str) -> Result<(String, Option<u16>), SshError> {
    if host_port.is_empty() {
        return Err(SshError::InvalidHost(String::new()));
    }

    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some(close_idx) = after_open.find(']') else {
            return Err(SshError::InvalidHost(host_port.to_owned()));
        };
        let ipv6 = &after_open[..close_idx];
        if ipv6.is_empty() {
            return Err(SshError::InvalidHost(host_port.to_owned()));
        }
        let remainder = &after_open[close_idx + 1..];
        let port = if remainder.is_empty() {
            None
        } else if let Some(port_str) = remainder.strip_prefix(':') {
            Some(parse_port(port_str)?)
        } else {
            return Err(SshError::InvalidHost(host_port.to_owned()));
        };
        return Ok((ipv6.to_owned(), port));
    }

    match host_port.rsplit_once(':') {
        Some((host, port_str)) if !host.contains(':') => {
            if host.is_empty() {
                return Err(SshError::InvalidHost(host_port.to_owned()));
            }
            let port = parse_port(port_str)?;
            Ok((host.to_owned(), Some(port)))
        }
        _ => Ok((host_port.to_owned(), None)),
    }
}

fn parse_port(raw: &str) -> Result<u16, SshError> {
    let parsed = raw
        .parse::<u16>()
        .map_err(|_| SshError::InvalidPort(raw.to_owned()))?;
    if parsed == 0 {
        return Err(SshError::InvalidPort(raw.to_owned()));
    }
    Ok(parsed)
}

fn parse_proxy_jump_hops(jump: &str) -> Result<Vec<(String, Option<u16>)>, SshError> {
    if jump.is_empty()
        || jump.starts_with('-')
        || jump.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(
                    c,
                    '?' | '#'
                        | '%'
                        | '\''
                        | '"'
                        | '`'
                        | ';'
                        | '|'
                        | '&'
                        | '$'
                        | '('
                        | ')'
                        | '<'
                        | '>'
                        | '\\'
                        | '/'
                )
        })
    {
        return Err(SshError::UnsafeArgument(jump.to_owned()));
    }

    let mut hops = Vec::new();
    for raw_hop in jump.split(',') {
        if raw_hop.is_empty() || raw_hop.starts_with('-') {
            return Err(SshError::UnsafeArgument(jump.to_owned()));
        }
        let host_port = match raw_hop.split_once('@') {
            Some((user, hp)) => {
                if hp.contains('@') || validate_token(user).is_err() {
                    return Err(SshError::UnsafeArgument(jump.to_owned()));
                }
                hp
            }
            None => raw_hop,
        };
        let (host, port) = parse_host_and_port(host_port)
            .map_err(|_| SshError::UnsafeArgument(jump.to_owned()))?;
        validate_host(&host).map_err(|_| SshError::UnsafeArgument(jump.to_owned()))?;
        hops.push((host, port));
    }

    if hops.is_empty() {
        return Err(SshError::UnsafeArgument(jump.to_owned()));
    }
    Ok(hops)
}

fn is_safe_control_path(cp: &str) -> bool {
    !cp.is_empty()
        && !cp.starts_with('-')
        && !cp.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(
                    c,
                    '\'' | '"' | '`' | ';' | '|' | '&' | '$' | '(' | ')' | '<' | '>'
                )
        })
}

fn validate_token(token: &str) -> Result<(), ()> {
    if token.is_empty()
        || token.starts_with('-')
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(());
    }
    Ok(())
}

fn validate_host(host: &str) -> Result<(), SshError> {
    if host.is_empty() || host.starts_with('-') || host == "." || host == ".." {
        return Err(SshError::InvalidHost(host.to_owned()));
    }
    if host.contains(':') {
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(SshError::InvalidHost(host.to_owned()));
        }
        return Ok(());
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(SshError::InvalidHost(host.to_owned()));
    }
    Ok(())
}

fn contains_control_or_whitespace(s: &str) -> bool {
    s.chars().any(|c| c.is_control() || c.is_whitespace())
}
