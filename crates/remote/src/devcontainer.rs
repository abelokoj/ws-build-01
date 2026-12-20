//! JSONC-tolerant `.devcontainer/devcontainer.json` parser and Docker attach CLI builder.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default workspace mount point inside a DevContainer when `workspaceFolder` is omitted.
pub const DEFAULT_DEVCONTAINER_WORKSPACE: &str = "/workspaces";

/// Errors returned while reading, parsing, or attaching to a DevContainer specification.
#[derive(Debug, Error)]
pub enum DevContainerError {
    /// Filesystem read error while loading `.devcontainer/devcontainer.json`.
    #[error("failed to read devcontainer configuration: {0}")]
    Io(#[from] std::io::Error),
    /// JSONC syntax or schema deserialization error.
    #[error("failed to parse devcontainer.json: {0}")]
    Parse(#[from] serde_json::Error),
    /// Container ID, workspace folder, or remote user failed safety validation.
    #[error("invalid Docker attach argument `{0}`")]
    InvalidArgument(String),
}

/// Dockerfile build section inside `devcontainer.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevContainerBuild {
    /// Path to the Dockerfile relative to the devcontainer configuration directory.
    #[serde(alias = "dockerFile")]
    pub dockerfile: Option<String>,
    /// Build context path relative to the devcontainer configuration directory.
    pub context: Option<String>,
    /// Optional multi-stage Dockerfile build target.
    pub target: Option<String>,
    /// Key-value pairs forwarded as Docker `--build-arg` entries.
    #[serde(default)]
    pub args: BTreeMap<String, String>,
}

/// One or multiple Compose file paths specified via `dockerComposeFile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DockerComposeFiles {
    /// Single Compose file path.
    Single(String),
    /// Ordered list of Compose override file paths.
    Multiple(Vec<String>),
}

/// Port forwarding entry accepted by `forwardPorts` (integer port or `host:container` label).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PortSpec {
    /// Numeric container port forwarded to the matching host port.
    Number(u16),
    /// String form such as `"8080"` or `"service:5432"`.
    Labelled(String),
}

/// Container mount specification accepted by `mounts` (Docker `--mount` string or object).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MountSpec {
    /// Raw Docker `--mount` key-value string (for example, `"source=cache,target=/cache,type=volume"`).
    Raw(String),
    /// Structured mount descriptor.
    Object {
        /// Optional host path or named volume source.
        source: Option<String>,
        /// Destination mount path inside the container.
        target: String,
        /// Mount type such as `"bind"` or `"volume"`.
        #[serde(rename = "type")]
        mount_type: String,
    },
}

/// Single command form inside a lifecycle hook (shell string or argv array).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CommandEntry {
    /// Command executed through the container shell.
    Shell(String),
    /// Direct argv vector executed without shell interpolation.
    Args(Vec<String>),
}

/// Lifecycle command accepted by `postCreateCommand`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LifecycleCommand {
    /// Single shell command string.
    Shell(String),
    /// Direct argv list.
    Args(Vec<String>),
    /// Named map of commands executed in parallel.
    Parallel(BTreeMap<String, CommandEntry>),
}

/// Parsed `.devcontainer/devcontainer.json` specification.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevContainerSpec {
    /// Display name for the development container.
    pub name: Option<String>,
    /// Prebuilt OCI image reference.
    pub image: Option<String>,
    /// Dockerfile build parameters.
    pub build: Option<DevContainerBuild>,
    /// Docker Compose file or list of Compose files.
    pub docker_compose_file: Option<DockerComposeFiles>,
    /// Target Compose service name when `docker_compose_file` is configured.
    pub service: Option<String>,
    /// Default workspace folder opened inside the container.
    pub workspace_folder: Option<String>,
    /// Ports forwarded from the container to the host.
    #[serde(default)]
    pub forward_ports: Vec<PortSpec>,
    /// Additional bind or volume mounts.
    #[serde(default)]
    pub mounts: Vec<MountSpec>,
    /// Lifecycle hook executed after container creation.
    pub post_create_command: Option<LifecycleCommand>,
    /// Username inside the container for editor and agent processes.
    pub remote_user: Option<String>,
    /// Dev Container Features keyed by feature URI or shorthand ID.
    #[serde(default)]
    pub features: BTreeMap<String, serde_json::Value>,
}

impl DevContainerSpec {
    /// Parses a JSONC-formatted `devcontainer.json` string (supporting `//`, `/* ... */`, and trailing commas).
    pub fn parse_jsonc(input: &str) -> Result<Self, DevContainerError> {
        let stripped = strip_jsonc(input);
        let spec: Self = serde_json::from_str(&stripped)?;
        Ok(spec)
    }

    /// Reads and parses a `.devcontainer/devcontainer.json` file from disk.
    pub fn from_file(path: &Path) -> Result<Self, DevContainerError> {
        let raw = fs::read_to_string(path)?;
        Self::parse_jsonc(&raw)
    }

    /// Returns the configured `workspaceFolder`, falling back to [`DEFAULT_DEVCONTAINER_WORKSPACE`].
    #[must_use]
    pub fn effective_workspace_folder(&self) -> &str {
        self.workspace_folder
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_DEVCONTAINER_WORKSPACE)
    }
}

/// Builds `docker` CLI arguments to attach an interactive stdio agent inside a running container.
///
/// When `command` is empty, defaults to `["ecclesia-remote-agent", "--stdio"]`.
pub fn build_docker_attach_args(
    container_id: &str,
    workspace_folder: &str,
    remote_user: Option<&str>,
    command: &[&str],
) -> Result<Vec<String>, DevContainerError> {
    if container_id.is_empty()
        || container_id.starts_with('-')
        || container_id
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(DevContainerError::InvalidArgument(container_id.to_owned()));
    }
    if workspace_folder.is_empty() || workspace_folder.chars().any(char::is_control) {
        return Err(DevContainerError::InvalidArgument(
            workspace_folder.to_owned(),
        ));
    }

    let mut args = vec![
        "exec".to_owned(),
        "-i".to_owned(),
        "-w".to_owned(),
        workspace_folder.to_owned(),
    ];

    if let Some(user) = remote_user {
        if user.is_empty()
            || user.starts_with('-')
            || user.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(DevContainerError::InvalidArgument(user.to_owned()));
        }
        args.push("-u".to_owned());
        args.push(user.to_owned());
    }

    args.push(container_id.to_owned());

    if command.is_empty() {
        args.push("ecclesia-remote-agent".to_owned());
        args.push("--stdio".to_owned());
    } else {
        for &part in command {
            if part.chars().any(char::is_control) {
                return Err(DevContainerError::InvalidArgument(part.to_owned()));
            }
            args.push(part.to_owned());
        }
    }

    Ok(args)
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas from JSONC input
/// while leaving string literals intact.
#[must_use]
pub fn strip_jsonc(input: &str) -> String {
    let without_comments = strip_comments(input);
    strip_trailing_commas(&without_comments)
}

fn strip_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        if in_string {
            let Some(ch) = input[i..].chars().next() else {
                break;
            };
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }

        if bytes[i] == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }

        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }

        if ch == ',' {
            let mut lookahead = i + 1;
            while lookahead < bytes.len() && bytes[lookahead].is_ascii_whitespace() {
                lookahead += 1;
            }
            if lookahead < bytes.len() && matches!(bytes[lookahead], b'}' | b']') {
                i += 1;
                continue;
            }
        }

        out.push(ch);
        i += ch.len_utf8();
    }

    out
}
