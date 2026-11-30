//! Versioned binary-framed JSON multiplexed RPC protocol for remote workspaces.
//!
//! Every message exchanged between the local Ecclesia Editor client and a remote workspace
//! agent (over SSH stdio, WSL2 bridge, or Docker `exec`) is wrapped in a length-prefixed
//! binary frame carrying [`REMOTE_FRAME_MAGIC`], [`REMOTE_PROTOCOL_VERSION`], and a UTF-8
//! JSON [`RpcEnvelope`].

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

/// Current wire protocol version for remote RPC framing and envelopes.
pub const REMOTE_PROTOCOL_VERSION: u32 = 1;

/// Four-byte magic prefix identifying an Ecclesia remote RPC binary frame (`"ECRM"`).
pub const REMOTE_FRAME_MAGIC: [u8; 4] = *b"ECRM";

/// Fixed byte length of a binary frame header (`magic` + `version` + `payload_len`).
pub const REMOTE_FRAME_HEADER_LEN: usize = 12;

/// Maximum permitted payload size for a single RPC frame (16 MiB).
pub const MAX_REMOTE_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Default maximum number of automatic reconnect attempts before entering [`ReconnectPhase::Exhausted`].
pub const DEFAULT_MAX_RECONNECT_ATTEMPTS: u32 = 8;

/// Default initial reconnect delay in milliseconds.
pub const DEFAULT_BASE_BACKOFF_MS: u64 = 250;

/// Default upper bound for exponential reconnect backoff in milliseconds.
pub const DEFAULT_MAX_BACKOFF_MS: u64 = 30_000;

/// Errors produced while encoding, decoding, or validating remote RPC frames.
#[derive(Debug, Error)]
pub enum ProtocolError {
    /// The input buffer does not yet contain a complete header or payload.
    #[error("incomplete RPC frame: need at least {needed} bytes, have {available}")]
    IncompleteFrame {
        /// Minimum total bytes required to decode the frame.
        needed: usize,
        /// Bytes currently available in the buffer.
        available: usize,
    },
    /// The frame did not start with [`REMOTE_FRAME_MAGIC`].
    #[error("invalid RPC frame magic bytes")]
    InvalidMagic,
    /// The frame or envelope declared an unsupported protocol version.
    #[error("unsupported remote protocol version {found} (expected {expected})")]
    UnsupportedVersion {
        /// Version advertised by the peer.
        found: u32,
        /// Version required by this client.
        expected: u32,
    },
    /// The declared payload length exceeds [`MAX_REMOTE_FRAME_BYTES`].
    #[error("RPC frame payload length {len} exceeds maximum of {max} bytes")]
    FrameTooLarge {
        /// Declared payload byte length.
        len: usize,
        /// Configured upper bound.
        max: usize,
    },
    /// JSON serialization or deserialization failed.
    #[error("RPC JSON codec error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Destination descriptor for a remote workspace session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteTarget {
    /// Remote host reached over OpenSSH (`ssh://[user@]host[:port]/path`).
    Ssh {
        /// Optional SSH login username; when `None`, OpenSSH consults `~/.ssh/config`.
        user: Option<String>,
        /// Hostname, SSH config alias, or IP address.
        host: String,
        /// Optional TCP port; when `None`, OpenSSH uses `~/.ssh/config` or port `22`.
        port: Option<u16>,
        /// Workspace path on the remote machine.
        path: String,
    },
    /// Local Windows Subsystem for Linux 2 distribution.
    Wsl {
        /// Installed WSL distribution name (for example, `"Ubuntu-24.04"`).
        distro: String,
        /// POSIX workspace path inside the distribution.
        path: String,
    },
    /// Running OCI or Docker development container.
    DevContainer {
        /// Container identifier or container name.
        container_id: String,
        /// Workspace directory inside the container.
        workspace_folder: String,
    },
}

impl RemoteTarget {
    /// Returns the workspace directory path inside the remote environment.
    #[must_use]
    pub fn workspace_path(&self) -> &str {
        match self {
            Self::Ssh { path, .. } | Self::Wsl { path, .. } => path,
            Self::DevContainer {
                workspace_folder, ..
            } => workspace_folder,
        }
    }

    /// Returns a concise human-readable label suitable for window titles and status bars.
    #[must_use]
    pub fn display_label(&self) -> String {
        match self {
            Self::Ssh {
                user,
                host,
                port,
                path,
            } => {
                let mut label = String::from("ssh://");
                if let Some(u) = user {
                    label.push_str(u);
                    label.push('@');
                }
                label.push_str(host);
                if let Some(p) = port {
                    label.push(':');
                    label.push_str(&p.to_string());
                }
                label.push_str(path);
                label
            }
            Self::Wsl { distro, path } => format!("wsl://{distro}{path}"),
            Self::DevContainer {
                container_id,
                workspace_folder,
            } => format!("devcontainer://{container_id}{workspace_folder}"),
        }
    }

    /// Returns `true` when the transport operates strictly over local host IPC.
    #[must_use]
    pub fn is_local_transport(&self) -> bool {
        matches!(self, Self::Wsl { .. } | Self::DevContainer { .. })
    }
}

/// Policy controlling whether missing parent directories are created during [`RemoteRequest::WriteFile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParentDirPolicy {
    /// Fail if the parent directory does not already exist.
    #[default]
    RequireExisting,
    /// Create any missing parent directories before writing.
    CreateMissing,
}

/// Policy controlling whether dot-prefixed hidden entries appear in [`RemoteRequest::ListDir`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenFilesPolicy {
    /// Omit dot-prefixed hidden entries.
    Exclude,
    /// Include dot-prefixed hidden entries.
    #[default]
    Include,
}

/// Case-matching strategy for [`RemoteRequest::SearchProject`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchCaseMode {
    /// Match exact character case.
    Sensitive,
    /// Ignore ASCII/Unicode case differences.
    Insensitive,
    /// Case-insensitive unless the query contains an uppercase character.
    #[default]
    Smart,
}

/// Filesystem node kind reported in [`RemoteDirEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteEntryKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Symbolic link.
    Symlink,
    /// Special or unrecognized filesystem node.
    Other,
}

/// Indicates whether a read or search response returned all available data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultCompleteness {
    /// All available bytes or matches were returned.
    Complete,
    /// Output was truncated to honor a configured limit.
    Truncated,
}

/// Metadata for a single entry returned by [`RemoteResponse::DirListing`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteDirEntry {
    /// Entry basename.
    pub name: String,
    /// Entry filesystem kind.
    pub kind: RemoteEntryKind,
    /// Size in bytes (typically `0` for directories).
    pub size_bytes: u64,
}

/// One matching line returned by [`RemoteResponse::SearchResults`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSearchMatch {
    /// Workspace-relative file path.
    pub path: String,
    /// One-based line number.
    pub line: u32,
    /// One-based column offset of the match start.
    pub column: u32,
    /// Trimmed line preview containing the match.
    pub preview: String,
}

/// Structured RPC error categories returned by a remote agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteErrorCode {
    /// Requested path or resource does not exist.
    NotFound,
    /// Remote OS rejected the operation due to insufficient permissions.
    PermissionDenied,
    /// Request parameters failed validation.
    InvalidRequest,
    /// Session token was unknown or expired and requires a fresh session.
    SessionExpired,
    /// Underlying command, PTY, or LSP proxy encountered an error.
    InternalError,
}

/// Client-to-remote multiplexed RPC request variants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RemoteRequest {
    /// Latency and liveness heartbeat check.
    Ping {
        /// Client Unix timestamp in milliseconds.
        client_timestamp_ms: u64,
    },
    /// Reads raw bytes from a remote file.
    ReadFile {
        /// Remote file path.
        path: String,
        /// Optional starting byte offset.
        offset: Option<u64>,
        /// Optional maximum number of bytes to read.
        max_bytes: Option<usize>,
    },
    /// Writes Base64-encoded bytes to a remote file.
    WriteFile {
        /// Remote destination path.
        path: String,
        /// Base64-encoded file contents.
        contents_base64: String,
        /// Policy for missing parent directories.
        parent_dirs: ParentDirPolicy,
    },
    /// Lists directory entries on the remote filesystem.
    ListDir {
        /// Remote directory path.
        path: String,
        /// Whether to include hidden files.
        hidden: HiddenFilesPolicy,
    },
    /// Runs a ripgrep-style project search on the remote host.
    SearchProject {
        /// Search root path on the remote host.
        root: String,
        /// Literal or pattern search query.
        query: String,
        /// Case-matching strategy.
        case_mode: SearchCaseMode,
        /// Maximum number of matches to return.
        max_results: usize,
    },
    /// Spawns a remote pseudoterminal session.
    SpawnPty {
        /// Initial terminal width in character columns.
        cols: u16,
        /// Initial terminal height in character rows.
        rows: u16,
        /// Optional working directory for the spawned shell.
        cwd: Option<String>,
        /// Optional explicit shell executable path.
        shell: Option<String>,
    },
    /// Executes a scoped Git CLI command inside a remote repository.
    GitCommand {
        /// Repository root directory on the remote host.
        repo_root: String,
        /// Arguments passed directly to `git` without shell interpolation.
        args: Vec<String>,
    },
    /// Forwards a JSON-RPC Language Server Protocol payload to a remote language server.
    LspProxy {
        /// Logical language server identifier (for example, `"rust-analyzer"`).
        server_id: String,
        /// Raw JSON-RPC message text.
        message_json: String,
    },
    /// Reattaches to an existing remote session after a transient disconnect.
    ResumeSession {
        /// Opaque session token issued when the session was established.
        session_token: String,
        /// Last response sequence number acknowledged by the client.
        last_seen_seq: u64,
    },
}

/// Remote-to-client multiplexed RPC response variants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RemoteResponse {
    /// Reply to [`RemoteRequest::Ping`].
    Pong {
        /// Echoed client timestamp in milliseconds.
        client_timestamp_ms: u64,
        /// Remote server timestamp in milliseconds.
        server_timestamp_ms: u64,
        /// Protocol version supported by the remote agent.
        protocol_version: u32,
    },
    /// Reply to [`RemoteRequest::ReadFile`].
    FileContents {
        /// Remote file path that was read.
        path: String,
        /// Base64-encoded file slice.
        contents_base64: String,
        /// Total file size in bytes on disk.
        total_size: u64,
        /// Whether the full file was returned or truncated.
        completeness: ResultCompleteness,
    },
    /// Reply to [`RemoteRequest::WriteFile`].
    WriteAck {
        /// Remote file path that was written.
        path: String,
        /// Number of decoded bytes written.
        bytes_written: usize,
    },
    /// Reply to [`RemoteRequest::ListDir`].
    DirListing {
        /// Listed remote directory path.
        path: String,
        /// Entries discovered in the directory.
        entries: Vec<RemoteDirEntry>,
    },
    /// Reply to [`RemoteRequest::SearchProject`].
    SearchResults {
        /// Matching search hits.
        matches: Vec<RemoteSearchMatch>,
        /// Whether additional matches existed beyond `max_results`.
        completeness: ResultCompleteness,
    },
    /// Reply to [`RemoteRequest::SpawnPty`].
    PtySpawned {
        /// Multiplexed identifier for the newly spawned remote PTY.
        pty_id: u64,
    },
    /// Reply to [`RemoteRequest::GitCommand`].
    GitOutput {
        /// Process exit code returned by `git`.
        exit_code: i32,
        /// Captured standard output.
        stdout: String,
        /// Captured standard error.
        stderr: String,
    },
    /// Reply to [`RemoteRequest::LspProxy`].
    LspProxyReply {
        /// Logical language server identifier.
        server_id: String,
        /// Raw JSON-RPC response message text.
        message_json: String,
    },
    /// Reply to [`RemoteRequest::ResumeSession`].
    SessionResumed {
        /// Confirmed active session token.
        session_token: String,
        /// Number of buffered remote events replayed after `last_seen_seq`.
        replayed_events: u64,
    },
    /// Structured error returned when a request could not be completed.
    Error {
        /// Machine-readable error category.
        code: RemoteErrorCode,
        /// Human-readable diagnostic message.
        message: String,
    },
}

/// Multiplexed RPC envelope wrapping either a [`RemoteRequest`] or [`RemoteResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcEnvelope<T> {
    /// Protocol version (`REMOTE_PROTOCOL_VERSION`).
    pub version: u32,
    /// Monotonic client-assigned request correlation ID.
    pub request_id: u64,
    /// Optional opaque session token binding the message to a resumable remote session.
    pub session_token: Option<String>,
    /// Typed request or response payload.
    pub payload: T,
}

impl<T> RpcEnvelope<T> {
    /// Creates a new envelope tagged with [`REMOTE_PROTOCOL_VERSION`].
    #[must_use]
    pub fn new(request_id: u64, session_token: Option<String>, payload: T) -> Self {
        Self {
            version: REMOTE_PROTOCOL_VERSION,
            request_id,
            session_token,
            payload,
        }
    }
}

impl<T: Serialize> RpcEnvelope<T> {
    /// Encodes the envelope into a versioned binary-framed packet:
    /// `[MAGIC: 4B][VERSION: u32 BE][LEN: u32 BE][JSON payload]`.
    pub fn encode_frame(&self) -> Result<Vec<u8>, ProtocolError> {
        let json = serde_json::to_vec(self)?;
        if json.len() > MAX_REMOTE_FRAME_BYTES {
            return Err(ProtocolError::FrameTooLarge {
                len: json.len(),
                max: MAX_REMOTE_FRAME_BYTES,
            });
        }
        let len_u32 = u32::try_from(json.len()).map_err(|_| ProtocolError::FrameTooLarge {
            len: json.len(),
            max: MAX_REMOTE_FRAME_BYTES,
        })?;
        let mut frame = Vec::with_capacity(REMOTE_FRAME_HEADER_LEN + json.len());
        frame.extend_from_slice(&REMOTE_FRAME_MAGIC);
        frame.extend_from_slice(&self.version.to_be_bytes());
        frame.extend_from_slice(&len_u32.to_be_bytes());
        frame.extend_from_slice(&json);
        Ok(frame)
    }
}

impl<T: DeserializeOwned> RpcEnvelope<T> {
    /// Decodes one versioned binary-framed envelope from the front of `bytes`, returning
    /// the decoded envelope and the total number of bytes consumed.
    pub fn decode_frame(bytes: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if bytes.len() < REMOTE_FRAME_HEADER_LEN {
            return Err(ProtocolError::IncompleteFrame {
                needed: REMOTE_FRAME_HEADER_LEN,
                available: bytes.len(),
            });
        }
        if bytes[0..4] != REMOTE_FRAME_MAGIC {
            return Err(ProtocolError::InvalidMagic);
        }
        let version = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != REMOTE_PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion {
                found: version,
                expected: REMOTE_PROTOCOL_VERSION,
            });
        }
        let payload_len = usize::try_from(u32::from_be_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11],
        ]))
        .unwrap_or(usize::MAX);
        if payload_len > MAX_REMOTE_FRAME_BYTES {
            return Err(ProtocolError::FrameTooLarge {
                len: payload_len,
                max: MAX_REMOTE_FRAME_BYTES,
            });
        }
        let total_len = REMOTE_FRAME_HEADER_LEN.saturating_add(payload_len);
        if bytes.len() < total_len {
            return Err(ProtocolError::IncompleteFrame {
                needed: total_len,
                available: bytes.len(),
            });
        }
        let envelope: Self = serde_json::from_slice(&bytes[REMOTE_FRAME_HEADER_LEN..total_len])?;
        if envelope.version != REMOTE_PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion {
                found: envelope.version,
                expected: REMOTE_PROTOCOL_VERSION,
            });
        }
        Ok((envelope, total_len))
    }
}

/// Lifecycle state of a resilient remote connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ReconnectPhase {
    /// Not yet connected or explicitly closed by the user.
    Disconnected,
    /// Performing the initial transport handshake.
    Connecting,
    /// Active session receiving heartbeats and RPC responses.
    Connected,
    /// Attempting to reattach with the existing session token after a transport drop.
    Reconnecting {
        /// One-based retry counter for the current outage.
        attempt: u32,
        /// Backoff delay in milliseconds before the next attempt.
        backoff_ms: u64,
    },
    /// Exhausted all configured reconnect attempts; manual user intervention is required.
    Exhausted,
}

/// Tracks session token continuity and capped exponential backoff for resilient reconnects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectState {
    session_token: String,
    target: RemoteTarget,
    phase: ReconnectPhase,
    last_acked_seq: u64,
    max_attempts: u32,
    base_backoff_ms: u64,
    max_backoff_ms: u64,
}

impl ReconnectState {
    /// Creates a new [`ReconnectState`] initialized in [`ReconnectPhase::Connecting`] with default retry policy.
    #[must_use]
    pub fn new(target: RemoteTarget, session_token: impl Into<String>) -> Self {
        Self {
            session_token: session_token.into(),
            target,
            phase: ReconnectPhase::Connecting,
            last_acked_seq: 0,
            max_attempts: DEFAULT_MAX_RECONNECT_ATTEMPTS,
            base_backoff_ms: DEFAULT_BASE_BACKOFF_MS,
            max_backoff_ms: DEFAULT_MAX_BACKOFF_MS,
        }
    }

    /// Overrides retry limits and backoff timings.
    #[must_use]
    pub fn with_policy(
        mut self,
        max_attempts: u32,
        base_backoff_ms: u64,
        max_backoff_ms: u64,
    ) -> Self {
        self.max_attempts = max_attempts;
        self.base_backoff_ms = base_backoff_ms.max(1);
        self.max_backoff_ms = max_backoff_ms.max(self.base_backoff_ms);
        self
    }

    /// Returns the opaque session token used to resume the remote workspace without losing state.
    #[must_use]
    pub fn session_token(&self) -> &str {
        &self.session_token
    }

    /// Returns the remote target bound to this session.
    #[must_use]
    pub fn target(&self) -> &RemoteTarget {
        &self.target
    }

    /// Returns the current [`ReconnectPhase`].
    #[must_use]
    pub fn phase(&self) -> ReconnectPhase {
        self.phase
    }

    /// Returns the highest sequence number acknowledged by the client.
    #[must_use]
    pub fn last_acked_seq(&self) -> u64 {
        self.last_acked_seq
    }

    /// Transitions the session into [`ReconnectPhase::Connected`], resetting retry backoff.
    pub fn mark_connected(&mut self) {
        self.phase = ReconnectPhase::Connected;
    }

    /// Transitions the session into [`ReconnectPhase::Disconnected`] after an intentional close.
    pub fn mark_disconnected(&mut self) {
        self.phase = ReconnectPhase::Disconnected;
    }

    /// Advances the last acknowledged sequence counter monotonically.
    pub fn record_ack(&mut self, seq: u64) {
        if seq > self.last_acked_seq {
            self.last_acked_seq = seq;
        }
    }

    /// Records a transport drop or failed reconnect attempt and computes the next [`ReconnectPhase`].
    pub fn on_disconnect(&mut self) -> ReconnectPhase {
        let next_attempt = match self.phase {
            ReconnectPhase::Reconnecting { attempt, .. } => attempt.saturating_add(1),
            ReconnectPhase::Exhausted => return ReconnectPhase::Exhausted,
            ReconnectPhase::Disconnected
            | ReconnectPhase::Connecting
            | ReconnectPhase::Connected => 1,
        };

        if next_attempt > self.max_attempts {
            self.phase = ReconnectPhase::Exhausted;
            return self.phase;
        }

        let shift = next_attempt.saturating_sub(1).min(30);
        let multiplier = 1u64 << shift;
        let backoff_ms = self
            .base_backoff_ms
            .saturating_mul(multiplier)
            .min(self.max_backoff_ms);

        self.phase = ReconnectPhase::Reconnecting {
            attempt: next_attempt,
            backoff_ms,
        };
        self.phase
    }

    /// Builds a [`RemoteRequest::ResumeSession`] carrying the session token and sequence watermark.
    #[must_use]
    pub fn build_resume_request(&self) -> RemoteRequest {
        RemoteRequest::ResumeSession {
            session_token: self.session_token.clone(),
            last_seen_seq: self.last_acked_seq,
        }
    }
}
