//! Debug Adapter Protocol (DAP) `Content-Length` framing and `NetGate`-validated transports.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use ecclesia_net::{NetGate, NetGateError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum accepted DAP payload size (64 MiB).
pub const DEFAULT_MAX_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;

/// Default maximum accepted DAP header block size (16 KiB) before discarding headerless noise.
pub const DEFAULT_MAX_HEADER_BYTES: usize = 16 * 1024;

/// Client-to-adapter or adapter-to-client DAP request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DapRequest {
    /// Monotonically increasing sequence number.
    pub seq: u64,
    /// DAP command name (e.g., `"initialize"`, `"launch"`, `"setBreakpoints"`).
    pub command: String,
    /// Optional command-specific JSON arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<serde_json::Value>,
}

/// Response to a prior [`DapRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DapResponse {
    /// Sequence number of this response message.
    pub seq: u64,
    /// Sequence number of the originating request.
    pub request_seq: u64,
    /// Outcome indicator (`true` if the command succeeded).
    pub success: bool,
    /// Command name echoed from the originating request.
    pub command: String,
    /// Optional short error message when `success` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Optional response payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<serde_json::Value>,
}

/// Asynchronous DAP event emitted by a debug adapter (e.g., `"stopped"`, `"output"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DapEvent {
    /// Sequence number of this event message.
    pub seq: u64,
    /// Event identifier (e.g., `"initialized"`, `"stopped"`, `"terminated"`).
    pub event: String,
    /// Optional event-specific payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<serde_json::Value>,
}

/// Discriminated Debug Adapter Protocol message (`"type": "request" | "response" | "event"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum DapMessage {
    /// DAP request message.
    Request(DapRequest),
    /// DAP response message.
    Response(DapResponse),
    /// DAP event message.
    Event(DapEvent),
}

impl DapMessage {
    /// Constructs a DAP request message.
    #[must_use]
    pub fn request(
        seq: u64,
        command: impl Into<String>,
        arguments: Option<serde_json::Value>,
    ) -> Self {
        Self::Request(DapRequest {
            seq,
            command: command.into(),
            arguments,
        })
    }

    /// Constructs a successful DAP response message.
    #[must_use]
    pub fn response_ok(
        seq: u64,
        request_seq: u64,
        command: impl Into<String>,
        body: Option<serde_json::Value>,
    ) -> Self {
        Self::Response(DapResponse {
            seq,
            request_seq,
            success: true,
            command: command.into(),
            message: None,
            body,
        })
    }

    /// Constructs a failed DAP response message.
    #[must_use]
    pub fn response_err(
        seq: u64,
        request_seq: u64,
        command: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::Response(DapResponse {
            seq,
            request_seq,
            success: false,
            command: command.into(),
            message: Some(message.into()),
            body: None,
        })
    }

    /// Constructs a DAP event message.
    #[must_use]
    pub fn event(seq: u64, event: impl Into<String>, body: Option<serde_json::Value>) -> Self {
        Self::Event(DapEvent {
            seq,
            event: event.into(),
            body,
        })
    }
}

/// Errors produced by DAP framing or transport policy enforcement.
#[derive(Debug, Error)]
pub enum DapProtocolError {
    /// Failed to serialize a DAP message to JSON.
    #[error("failed to serialize DAP message: {0}")]
    Serialize(#[from] serde_json::Error),
    /// Failed to deserialize an inbound DAP payload.
    #[error("failed to deserialize DAP payload: {source}")]
    Deserialize {
        /// Underlying serde JSON error.
        source: serde_json::Error,
        /// Lossy UTF-8 snapshot of the offending payload.
        payload: String,
    },
    /// Malformed or non-UTF-8 `Content-Length` header block.
    #[error("malformed DAP frame header: {0}")]
    InvalidHeader(String),
    /// Header block did not contain a `Content-Length` field.
    #[error("missing Content-Length header in DAP frame")]
    MissingContentLength,
    /// Declared payload size exceeded the configured limit.
    #[error("DAP payload length {length} exceeds maximum allowed {limit} bytes")]
    PayloadTooLarge {
        /// Declared length in bytes.
        length: usize,
        /// Configured upper bound in bytes.
        limit: usize,
    },
    /// Empty or invalid TCP host specification.
    #[error("invalid DAP TCP target `{host}:{port}`")]
    InvalidTcpTarget {
        /// Offending host string.
        host: String,
        /// Target port number.
        port: u16,
    },
    /// Outbound TCP target was blocked by [`NetGate`].
    #[error("DAP TCP transport blocked by NetGate: {0}")]
    NetworkBlocked(#[from] NetGateError),
}

/// Encodes a [`DapMessage`] into a `Content-Length` framed byte buffer.
pub fn encode_dap_frame(msg: &DapMessage) -> Result<Vec<u8>, DapProtocolError> {
    let body = serde_json::to_vec(msg)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Incremental `Content-Length` frame decoder for Debug Adapter Protocol streams.
#[derive(Debug, Clone)]
pub struct DapFrameDecoder {
    buffer: Vec<u8>,
    read_offset: usize,
    max_payload_bytes: usize,
    max_header_bytes: usize,
    discard_remaining: usize,
}

impl Default for DapFrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl DapFrameDecoder {
    /// Creates a new decoder using [`DEFAULT_MAX_PAYLOAD_BYTES`] and [`DEFAULT_MAX_HEADER_BYTES`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_max_payload(DEFAULT_MAX_PAYLOAD_BYTES)
    }

    /// Creates a new decoder enforcing a custom maximum payload size in bytes.
    #[must_use]
    pub fn with_max_payload(max_payload_bytes: usize) -> Self {
        Self {
            buffer: Vec::with_capacity(4096),
            read_offset: 0,
            max_payload_bytes,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
            discard_remaining: 0,
        }
    }

    /// Returns the number of buffered, unconsumed bytes waiting for completion.
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.buffer.len().saturating_sub(self.read_offset)
    }

    /// Discards all buffered input bytes and resets any active oversized-frame drain state.
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.read_offset = 0;
        self.discard_remaining = 0;
    }

    /// Appends an incoming byte chunk and decodes all complete DAP messages.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<DapMessage, DapProtocolError>> {
        let mut chunk = chunk;
        if self.discard_remaining > 0 && self.read_offset == self.buffer.len() {
            let skip = chunk.len().min(self.discard_remaining);
            self.discard_remaining -= skip;
            chunk = &chunk[skip..];
        }
        if !chunk.is_empty() {
            self.buffer.extend_from_slice(chunk);
        }

        let mut messages = Vec::new();
        loop {
            if self.discard_remaining > 0 {
                let available = self.buffer.len().saturating_sub(self.read_offset);
                let to_discard = available.min(self.discard_remaining);
                self.read_offset += to_discard;
                self.discard_remaining -= to_discard;
                if self.discard_remaining > 0 {
                    break;
                }
                continue;
            }

            let unread = &self.buffer[self.read_offset..];
            if unread.is_empty() {
                break;
            }

            let Some((header_end, sep_len)) = find_header_end(unread) else {
                if unread.len() > self.max_header_bytes {
                    if let Some(resync) = find_line_start_content_length(unread, 1) {
                        self.read_offset += resync;
                    } else {
                        let drop_len = unread
                            .iter()
                            .rposition(|&b| b == b'\n')
                            .map_or(unread.len(), |pos| pos + 1)
                            .max(unread.len().saturating_sub(self.max_header_bytes / 2));
                        self.read_offset += drop_len;
                    }
                    messages.push(Err(DapProtocolError::InvalidHeader(format!(
                        "header exceeded maximum size of {} bytes without delimiter",
                        self.max_header_bytes
                    ))));
                    continue;
                }
                break;
            };

            if header_end > self.max_header_bytes {
                if let Some(resync) = find_line_start_content_length(&unread[..header_end], 1) {
                    self.read_offset += resync;
                } else {
                    self.read_offset += header_end + sep_len;
                }
                messages.push(Err(DapProtocolError::InvalidHeader(format!(
                    "header block of {header_end} bytes exceeded maximum size of {} bytes",
                    self.max_header_bytes
                ))));
                continue;
            }

            let header_bytes = &unread[..header_end];
            match parse_content_length(header_bytes) {
                Ok(content_length) => {
                    if content_length > self.max_payload_bytes {
                        self.read_offset += header_end + sep_len;
                        self.discard_remaining = content_length;
                        messages.push(Err(DapProtocolError::PayloadTooLarge {
                            length: content_length,
                            limit: self.max_payload_bytes,
                        }));
                        continue;
                    }

                    let body_start = self.read_offset + header_end + sep_len;
                    let body_end = body_start.saturating_add(content_length);
                    if body_end > self.buffer.len() {
                        break;
                    }

                    let payload = &self.buffer[body_start..body_end];
                    let parsed = serde_json::from_slice::<DapMessage>(payload).map_err(|source| {
                        DapProtocolError::Deserialize {
                            source,
                            payload: String::from_utf8_lossy(payload).into_owned(),
                        }
                    });
                    self.read_offset = body_end;
                    messages.push(parsed);
                }
                Err(err) => {
                    let is_duplicate = matches!(
                        &err,
                        DapProtocolError::InvalidHeader(msg) if msg.contains("duplicate Content-Length")
                    );
                    if !is_duplicate
                        && let Some(resync) = find_line_start_content_length(header_bytes, 1)
                    {
                        self.read_offset += resync;
                    } else {
                        self.read_offset += header_end + sep_len;
                    }
                    messages.push(Err(err));
                }
            }
        }

        if self.read_offset == self.buffer.len() {
            self.buffer.clear();
            self.read_offset = 0;
        } else if self.read_offset >= 4096 && self.read_offset * 2 >= self.buffer.len() {
            self.buffer.drain(..self.read_offset);
            self.read_offset = 0;
        }

        messages
    }
}

/// Transport mechanism used to communicate with a debug adapter process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DapTransport {
    /// Local child process communicating over standard input/output pipes.
    Stdio {
        /// Executable path or binary name.
        command: String,
        /// Command-line arguments passed to the debug adapter.
        args: Vec<String>,
    },
    /// TCP socket connection to a local or remote debug adapter server.
    Tcp {
        /// Target IP literal or hostname (e.g., `"127.0.0.1"`, `"::1"`, `"localhost"`).
        host: String,
        /// Target TCP port.
        port: u16,
    },
    /// Local Unix domain socket path.
    UnixSocket(PathBuf),
}

impl DapTransport {
    /// Validates this transport against [`NetGate`] security and Air-Gapped Offline Mode policies.
    ///
    /// - [`DapTransport::Stdio`] and [`DapTransport::UnixSocket`] are purely local IPC and always pass.
    /// - [`DapTransport::Tcp`] validates IP literals and `"localhost"` via
    ///   [`NetGate::check_socket_addr`], and non-IP hostnames via [`NetGate::check_url`],
    ///   guaranteeing that Offline Mode hard-blocks all non-loopback endpoints before DNS/connect.
    pub fn validate(&self, gate: &NetGate) -> Result<(), DapProtocolError> {
        match self {
            Self::Stdio { .. } | Self::UnixSocket(_) => Ok(()),
            Self::Tcp { host, port } => {
                let trimmed = host.trim();
                if trimmed.is_empty() || *port == 0 {
                    return Err(DapProtocolError::InvalidTcpTarget {
                        host: host.clone(),
                        port: *port,
                    });
                }

                let bare = trimmed
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(trimmed);

                if bare.eq_ignore_ascii_case("localhost") {
                    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), *port);
                    gate.check_socket_addr(addr, "dap:tcp")?;
                    return Ok(());
                }

                if let Ok(ip) = bare.parse::<IpAddr>() {
                    let addr = SocketAddr::new(ip, *port);
                    gate.check_socket_addr(addr, "dap:tcp")?;
                    return Ok(());
                }

                if bare.is_empty()
                    || bare.chars().any(|c| {
                        c.is_whitespace()
                            || c.is_control()
                            || matches!(c, '/' | '?' | '#' | '@' | ':' | '[' | ']' | '\\')
                    })
                {
                    return Err(DapProtocolError::InvalidTcpTarget {
                        host: host.clone(),
                        port: *port,
                    });
                }

                // Non-IP hostname: validate via NetGate::check_url prior to any DNS resolution.
                let synthetic_url = format!("tcp://{bare}:{port}");
                gate.check_url(&synthetic_url, "dap:tcp", None)?;
                Ok(())
            }
        }
    }
}

fn find_header_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\n' && bytes[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < bytes.len()
            && bytes[i] == b'\r'
            && bytes[i + 1] == b'\n'
            && bytes[i + 2] == b'\r'
            && bytes[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

fn parse_content_length(header_bytes: &[u8]) -> Result<usize, DapProtocolError> {
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|e| DapProtocolError::InvalidHeader(format!("non-UTF-8 header: {e}")))?;

    let mut content_length = None;
    for raw_line in header_str.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(DapProtocolError::InvalidHeader(format!(
                "missing ':' separator in header line `{line}`"
            )));
        };
        let key = name.trim();
        if key.is_empty() || key.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(DapProtocolError::InvalidHeader(format!(
                "invalid header field name `{key}`"
            )));
        }
        if key.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(DapProtocolError::InvalidHeader(
                    "duplicate Content-Length header".to_owned(),
                ));
            }
            let trimmed = value.trim();
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                return Err(DapProtocolError::InvalidHeader(format!(
                    "invalid Content-Length `{trimmed}`: expected ASCII digits only"
                )));
            }
            let parsed = trimmed.parse::<usize>().map_err(|e| {
                DapProtocolError::InvalidHeader(format!("invalid Content-Length `{trimmed}`: {e}"))
            })?;
            content_length = Some(parsed);
        }
    }

    content_length.ok_or(DapProtocolError::MissingContentLength)
}

fn find_line_start_content_length(haystack: &[u8], min_offset: usize) -> Option<usize> {
    const NEEDLE: &[u8] = b"content-length:";
    if haystack.len() < NEEDLE.len() {
        return None;
    }
    let mut i = min_offset;
    while i + NEEDLE.len() <= haystack.len() {
        if (i == 0 || haystack[i - 1] == b'\n')
            && haystack[i..i + NEEDLE.len()]
                .iter()
                .zip(NEEDLE.iter())
                .all(|(h, n)| h.to_ascii_lowercase() == *n)
        {
            return Some(i);
        }
        let Some(rel_nl) = haystack[i..].iter().position(|&b| b == b'\n') else {
            break;
        };
        i += rel_nl + 1;
    }
    None
}
