//! Streaming JSON-RPC 2.0 `Content-Length` framing encoder and decoder for LSP.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// JSON-RPC version string emitted on every outbound message.
pub const JSONRPC_VERSION: &str = "2.0";

/// Default maximum accepted JSON-RPC payload size (64 MiB).
pub const DEFAULT_MAX_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;

/// Default maximum accepted LSP header block size (16 KiB) before discarding headerless noise.
pub const DEFAULT_MAX_HEADER_BYTES: usize = 16 * 1024;

/// Standard JSON-RPC 2.0 and LSP error codes.
pub mod error_codes {
    /// Invalid JSON was received by the server.
    pub const PARSE_ERROR: i64 = -32700;
    /// The JSON sent is not a valid Request object.
    pub const INVALID_REQUEST: i64 = -32600;
    /// The method does not exist or is not available.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Invalid method parameter(s).
    pub const INVALID_PARAMS: i64 = -32602;
    /// Internal JSON-RPC error.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// LSP server has not received an `initialize` request yet.
    pub const SERVER_NOT_INITIALIZED: i64 = -32002;
    /// LSP request was cancelled by the client.
    pub const REQUEST_CANCELLED: i64 = -32800;
    /// LSP server detected that document content was modified while handling a request.
    pub const CONTENT_MODIFIED: i64 = -32801;
}

/// JSON-RPC 2.0 request/response identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RpcId {
    /// Numeric identifier.
    Int(i64),
    /// String identifier.
    String(String),
    /// Explicit JSON `null` identifier (used in JSON-RPC 2.0 error responses).
    Null,
}

impl From<i64> for RpcId {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<String> for RpcId {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for RpcId {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

/// JSON-RPC 2.0 error payload carried inside an [`RpcResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    /// Integer error code.
    pub code: i64,
    /// Human-readable short error description.
    pub message: String,
    /// Optional structured error details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// Outbound or inbound JSON-RPC 2.0 request expecting a response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcRequest {
    /// Protocol version (`"2.0"`).
    pub jsonrpc: String,
    /// Request correlation identifier.
    pub id: RpcId,
    /// LSP method name (e.g., `"textDocument/completion"`).
    pub method: String,
    /// Optional method parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

/// Outbound or inbound JSON-RPC 2.0 response to a prior request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcResponse {
    /// Protocol version (`"2.0"`).
    pub jsonrpc: String,
    /// Identifier of the request being answered.
    pub id: RpcId,
    /// Result payload when the request succeeded.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_present_value"
    )]
    pub result: Option<serde_json::Value>,
    /// Error payload when the request failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

/// One-way JSON-RPC 2.0 notification with no response identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcNotification {
    /// Protocol version (`"2.0"`).
    pub jsonrpc: String,
    /// Notification method name (e.g., `"textDocument/publishDiagnostics"`).
    pub method: String,
    /// Optional notification parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

/// Discriminated JSON-RPC 2.0 message exchanged over LSP stdio/socket streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcMessage {
    /// Request with both `id` and `method`.
    Request(RpcRequest),
    /// Response with `id` and either `result` or `error`.
    Response(RpcResponse),
    /// Notification with `method` and no `id`.
    Notification(RpcNotification),
}

impl RpcMessage {
    /// Constructs a JSON-RPC 2.0 request message.
    #[must_use]
    pub fn request(
        id: impl Into<RpcId>,
        method: impl Into<String>,
        params: Option<serde_json::Value>,
    ) -> Self {
        Self::Request(RpcRequest {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id: id.into(),
            method: method.into(),
            params,
        })
    }

    /// Constructs a successful JSON-RPC 2.0 response message.
    #[must_use]
    pub fn response_ok(id: impl Into<RpcId>, result: serde_json::Value) -> Self {
        Self::Response(RpcResponse {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id: id.into(),
            result: Some(result),
            error: None,
        })
    }

    /// Constructs a failed JSON-RPC 2.0 response message.
    #[must_use]
    pub fn response_err(id: impl Into<RpcId>, error: RpcError) -> Self {
        Self::Response(RpcResponse {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id: id.into(),
            result: None,
            error: Some(error),
        })
    }

    /// Constructs a JSON-RPC 2.0 notification message.
    #[must_use]
    pub fn notification(method: impl Into<String>, params: Option<serde_json::Value>) -> Self {
        Self::Notification(RpcNotification {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            method: method.into(),
            params,
        })
    }
}

#[derive(Deserialize)]
struct RawRpcEnvelope {
    #[serde(default = "default_jsonrpc")]
    jsonrpc: String,
    #[serde(default, deserialize_with = "deserialize_present_id")]
    id: Option<RpcId>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_present_value")]
    result: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

fn deserialize_present_value<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    serde_json::Value::deserialize(deserializer).map(Some)
}

fn deserialize_present_id<'de, D>(deserializer: D) -> Result<Option<RpcId>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    RpcId::deserialize(deserializer).map(Some)
}

fn default_jsonrpc() -> String {
    JSONRPC_VERSION.to_owned()
}

impl Serialize for RpcMessage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Request(req) => req.serialize(serializer),
            Self::Response(resp) => resp.serialize(serializer),
            Self::Notification(notif) => notif.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for RpcMessage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawRpcEnvelope::deserialize(deserializer)?;
        match (raw.id, raw.method) {
            (Some(id), Some(method)) => Ok(Self::Request(RpcRequest {
                jsonrpc: raw.jsonrpc,
                id,
                method,
                params: raw.params,
            })),
            (Some(id), None) => Ok(Self::Response(RpcResponse {
                jsonrpc: raw.jsonrpc,
                id,
                result: raw.result,
                error: raw.error,
            })),
            (None, Some(method)) => Ok(Self::Notification(RpcNotification {
                jsonrpc: raw.jsonrpc,
                method,
                params: raw.params,
            })),
            (None, None) => Err(serde::de::Error::custom(
                "JSON-RPC message must contain at least `id` or `method`",
            )),
        }
    }
}

/// Errors produced while encoding or decoding JSON-RPC 2.0 `Content-Length` frames.
#[derive(Debug, Error)]
pub enum CodecError {
    /// Failed to serialize an outbound JSON-RPC message.
    #[error("failed to serialize JSON-RPC message: {0}")]
    Serialize(#[from] serde_json::Error),
    /// Failed to deserialize an inbound JSON-RPC payload.
    #[error("failed to deserialize JSON-RPC payload: {source}")]
    Deserialize {
        /// Underlying JSON parsing error.
        source: serde_json::Error,
        /// UTF-8 lossy snapshot of the offending payload.
        payload: String,
    },
    /// Header section was malformed or non-UTF-8.
    #[error("malformed LSP frame header: {0}")]
    InvalidHeader(String),
    /// Header block terminated without a `Content-Length` field.
    #[error("missing Content-Length header in LSP frame")]
    MissingContentLength,
    /// Declared payload size exceeded the configured decoder safety limit.
    #[error("LSP payload length {length} exceeds maximum allowed {limit} bytes")]
    PayloadTooLarge {
        /// Declared `Content-Length` value.
        length: usize,
        /// Configured upper bound in bytes.
        limit: usize,
    },
}

/// Encodes a JSON-RPC 2.0 message into a `Content-Length` framed byte vector.
pub fn encode_frame(msg: &RpcMessage) -> Result<Vec<u8>, CodecError> {
    let body = serde_json::to_vec(msg)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Incremental, zero-copy-slicing JSON-RPC 2.0 `Content-Length` frame decoder.
///
/// Handles arbitrary partial reads, multiple frames in one chunk, both CRLF (`\r\n\r\n`)
/// and LF (`\n\n`) header delimiters, and recovers cleanly from malformed header noise.
#[derive(Debug, Clone)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
    read_offset: usize,
    max_payload_bytes: usize,
    max_header_bytes: usize,
    discard_remaining: usize,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameDecoder {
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

    /// Returns the number of unconsumed bytes currently buffered.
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

    /// Feeds an incoming byte chunk into the decoder and extracts all complete frames.
    ///
    /// Malformed headers emit an `Err(CodecError)` and advance the stream to the next
    /// recoverable frame boundary rather than poisoning the decoder.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<RpcMessage, CodecError>> {
        let mut chunk = chunk;
        if self.discard_remaining > 0 && self.read_offset == self.buffer.len() {
            let skip = chunk.len().min(self.discard_remaining);
            self.discard_remaining -= skip;
            chunk = &chunk[skip..];
        }
        if !chunk.is_empty() {
            self.buffer.extend_from_slice(chunk);
        }

        let mut results = Vec::new();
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
                    results.push(Err(CodecError::InvalidHeader(format!(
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
                results.push(Err(CodecError::InvalidHeader(format!(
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
                        results.push(Err(CodecError::PayloadTooLarge {
                            length: content_length,
                            limit: self.max_payload_bytes,
                        }));
                        continue;
                    }

                    let body_start = self.read_offset + header_end + sep_len;
                    let body_end = body_start.saturating_add(content_length);
                    if body_end > self.buffer.len() {
                        // Wait for more bytes to arrive.
                        break;
                    }

                    let payload = &self.buffer[body_start..body_end];
                    let parsed = serde_json::from_slice::<RpcMessage>(payload).map_err(|source| {
                        CodecError::Deserialize {
                            source,
                            payload: String::from_utf8_lossy(payload).into_owned(),
                        }
                    });
                    self.read_offset = body_end;
                    results.push(parsed);
                }
                Err(err) => {
                    let is_duplicate = matches!(
                        &err,
                        CodecError::InvalidHeader(msg) if msg.contains("duplicate Content-Length")
                    );
                    // Attempt resynchronization only at a line start (`\n`) when leading noise
                    // preceded a valid `Content-Length:` header, never on duplicate smuggling.
                    if !is_duplicate
                        && let Some(resync) = find_line_start_content_length(header_bytes, 1)
                    {
                        log::warn!("LSP codec resynchronizing after malformed prefix: {err}");
                        self.read_offset += resync;
                    } else {
                        log::warn!("LSP codec skipping malformed header block: {err}");
                        self.read_offset += header_end + sep_len;
                    }
                    results.push(Err(err));
                }
            }
        }

        self.compact_if_needed();
        results
    }

    fn compact_if_needed(&mut self) {
        if self.read_offset == self.buffer.len() {
            self.buffer.clear();
            self.read_offset = 0;
        } else if self.read_offset >= 4096 && self.read_offset * 2 >= self.buffer.len() {
            self.buffer.drain(..self.read_offset);
            self.read_offset = 0;
        }
    }
}

/// Finds the earliest `\r\n\r\n` or `\n\n` delimiter in `bytes`.
///
/// Returns `(header_end_index, separator_byte_length)`.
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

fn parse_content_length(header_bytes: &[u8]) -> Result<usize, CodecError> {
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|e| CodecError::InvalidHeader(format!("non-UTF-8 header: {e}")))?;

    let mut content_length = None;
    for raw_line in header_str.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(CodecError::InvalidHeader(format!(
                "missing ':' separator in header line `{line}`"
            )));
        };
        let key = name.trim();
        if key.is_empty() || key.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(CodecError::InvalidHeader(format!(
                "invalid header field name `{key}`"
            )));
        }
        if key.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(CodecError::InvalidHeader(
                    "duplicate Content-Length header".to_owned(),
                ));
            }
            let trimmed = value.trim();
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                return Err(CodecError::InvalidHeader(format!(
                    "invalid Content-Length `{trimmed}`: expected ASCII digits only"
                )));
            }
            let parsed = trimmed.parse::<usize>().map_err(|e| {
                CodecError::InvalidHeader(format!("invalid Content-Length `{trimmed}`: {e}"))
            })?;
            content_length = Some(parsed);
        }
    }

    content_length.ok_or(CodecError::MissingContentLength)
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
