//! Production-grade bidirectional JSON-RPC 2.0 LSP client for `tinymist lsp`.
//!
//! Communicates with a managed `tinymist lsp` child process over standard input/output using
//! `Content-Length` framing, tracks pushed `textDocument/publishDiagnostics` notifications in
//! real time, and supports completions, hover documentation, document formatting, and
//! `workspace/executeCommand` actions (`tinymist.pinMain`, `tinymist.clearCache`).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use ecclesia_net::{NetGate, NetworkMode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::backend::{
    BackendError, DiagnosticSeverity, apply_offline_env, configure_background_command,
};
use crate::config::TinymistConfig;

/// Maximum accepted LSP header block size (16 KiB).
const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Maximum accepted LSP JSON-RPC payload size (16 MiB).
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

/// A diagnostic pushed by `tinymist lsp` via `textDocument/publishDiagnostics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnosticItem {
    /// 0-based start line.
    pub line: u32,
    /// 0-based start column (UTF-16 code unit offset).
    pub col: u32,
    /// 0-based end line.
    pub end_line: u32,
    /// 0-based end column (UTF-16 code unit offset).
    pub end_col: u32,
    /// Normalized severity level.
    pub severity: DiagnosticSeverity,
    /// Human-readable diagnostic message.
    pub message: String,
    /// Optional diagnostic source (for example `"tinymist"`).
    pub source: Option<String>,
}

/// A completion candidate returned by `tinymist lsp` for `textDocument/completion`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionItem {
    /// Display label of the completion candidate.
    pub label: String,
    /// Human-readable LSP completion kind (e.g. `"Function"`, `"Keyword"`, `"Snippet"`).
    pub kind: String,
    /// Optional short type or parameter detail.
    pub detail: Option<String>,
    /// Optional Markdown or plain-text documentation.
    pub documentation: Option<String>,
    /// Text to insert when accepting this completion item.
    pub insert_text: String,
}

/// Hover documentation returned by `tinymist lsp` for `textDocument/hover`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspHoverInfo {
    /// Rendered Markdown or plain-text hover contents.
    pub contents: String,
    /// Optional 0-based start line of the hovered token range.
    pub range_start_line: Option<u32>,
    /// Optional 0-based end line of the hovered token range.
    pub range_end_line: Option<u32>,
}

/// A single LSP `TextEdit` describing a range replacement in a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspTextEdit {
    /// 0-based start line.
    pub start_line: u32,
    /// 0-based start column (UTF-16 code units).
    pub start_col: u32,
    /// 0-based end line.
    pub end_line: u32,
    /// 0-based end column (UTF-16 code units).
    pub end_col: u32,
    /// Replacement text for the specified range.
    pub new_text: String,
}

type PendingMap = Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>;
type DiagnosticsMap = Arc<Mutex<HashMap<String, (String, Vec<LspDiagnosticItem>)>>>;

/// Managed bidirectional JSON-RPC 2.0 client talking to a live `tinymist lsp` child process.
#[derive(Debug)]
pub struct TinymistLspClient {
    binary: PathBuf,
    pid: u32,
    formatter_indent_size: u32,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    child: Mutex<Option<Child>>,
    pending: PendingMap,
    diagnostics: DiagnosticsMap,
    diagnostics_revision: Arc<AtomicU64>,
    documents: Mutex<HashMap<String, String>>,
    reader_thread: Option<JoinHandle<()>>,
}

impl TinymistLspClient {
    /// Spawns `<binary> lsp`, performs the LSP `initialize` / `initialized` handshake, and starts
    /// the background JSON-RPC stdout reader thread.
    ///
    /// Honors Air-Gapped Offline Mode when `net_gate.mode() == NetworkMode::Offline` and hides
    /// console windows on Windows. The `initialize` handshake uses a bounded 2-second timeout so
    /// startup never hangs even if the server initializes lazily.
    pub fn start(
        binary: &Path,
        workspace_root: &Path,
        config: &TinymistConfig,
        net_gate: &NetGate,
    ) -> Result<Self, BackendError> {
        let mut cmd = Command::new(binary);
        cmd.arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if workspace_root.is_dir() {
            cmd.current_dir(workspace_root);
        }
        configure_background_command(&mut cmd);

        if net_gate.mode() == NetworkMode::Offline {
            apply_offline_env(&mut cmd);
            log::debug!(
                "starting `{}` lsp client in Air-Gapped Offline Mode",
                binary.display()
            );
        }

        let mut child = cmd.spawn().map_err(|source| BackendError::ProcessSpawn {
            binary: binary.to_string_lossy().into_owned(),
            source,
        })?;
        let pid = child.id();

        let Some(child_stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BackendError::ProcessSpawn {
                binary: binary.to_string_lossy().into_owned(),
                source: std::io::Error::new(
                    ErrorKind::BrokenPipe,
                    "tinymist lsp stdin pipe was not captured",
                ),
            });
        };
        let Some(child_stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BackendError::ProcessSpawn {
                binary: binary.to_string_lossy().into_owned(),
                source: std::io::Error::new(
                    ErrorKind::BrokenPipe,
                    "tinymist lsp stdout pipe was not captured",
                ),
            });
        };

        let init_options = build_lsp_initialization_options(config);
        let stdin_shared = Arc::new(Mutex::new(Some(child_stdin)));
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: DiagnosticsMap = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics_revision = Arc::new(AtomicU64::new(0));
        let alive = Arc::new(AtomicBool::new(true));

        let reader_stdin = Arc::clone(&stdin_shared);
        let reader_pending = Arc::clone(&pending);
        let reader_diagnostics = Arc::clone(&diagnostics);
        let reader_rev = Arc::clone(&diagnostics_revision);
        let reader_alive = Arc::clone(&alive);
        let reader_config_options = init_options.clone();

        let reader_thread = std::thread::Builder::new()
            .name("tinymist-lsp-reader".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(child_stdout);
                loop {
                    match read_lsp_frame(&mut reader) {
                        Ok(Some(msg)) => {
                            dispatch_incoming_message(
                                msg,
                                &reader_stdin,
                                &reader_pending,
                                &reader_diagnostics,
                                &reader_rev,
                                &reader_config_options,
                            );
                        }
                        Ok(None) => break,
                        Err(err) => {
                            log::debug!("tinymist lsp stdout reader stopped: {err}");
                            break;
                        }
                    }
                }
                reader_alive.store(false, Ordering::Release);
                if let Ok(mut map) = reader_pending.lock() {
                    map.clear();
                }
            })
            .ok();

        let client = Self {
            binary: binary.to_path_buf(),
            pid,
            formatter_indent_size: config.formatter_indent_size.max(1),
            next_id: AtomicU64::new(1),
            alive,
            stdin: stdin_shared,
            child: Mutex::new(Some(child)),
            pending,
            diagnostics,
            diagnostics_revision,
            documents: Mutex::new(HashMap::new()),
            reader_thread,
        };

        let root_uri = Self::path_to_file_uri(workspace_root);
        let workspace_name = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace");

        let init_params = json!({
            "processId": std::process::id(),
            "clientInfo": {
                "name": "Ecclesia Editor",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "rootUri": root_uri,
            "workspaceFolders": [{
                "uri": root_uri,
                "name": workspace_name,
            }],
            "capabilities": {
                "workspace": {
                    "configuration": true,
                    "executeCommand": {
                        "dynamicRegistration": false,
                    },
                    "workspaceFolders": true,
                },
                "textDocument": {
                    "synchronization": {
                        "didSave": true,
                        "willSave": false,
                        "willSaveWaitUntil": false,
                    },
                    "completion": {
                        "completionItem": {
                            "snippetSupport": false,
                            "documentationFormat": ["markdown", "plaintext"],
                        },
                    },
                    "hover": {
                        "contentFormat": ["markdown", "plaintext"],
                    },
                    "formatting": {
                        "dynamicRegistration": false,
                    },
                    "publishDiagnostics": {
                        "relatedInformation": true,
                    },
                },
            },
            "initializationOptions": init_options,
        });

        // Non-fatal 2s initialize timeout so startup never hangs.
        if let Err(err) = client.send_request("initialize", init_params, Duration::from_secs(2)) {
            log::debug!("tinymist lsp initialize handshake did not complete within 2s: {err}");
        }
        client.send_notification("initialized", json!({}));

        Ok(client)
    }

    /// Returns the OS process ID of the spawned `tinymist lsp` child process.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Returns `true` if the `tinymist lsp` child process and stdio loop are still alive.
    #[must_use]
    pub fn is_running(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        let Ok(mut guard) = self.child.lock() else {
            return false;
        };
        let Some(child) = guard.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                *guard = None;
                self.alive.store(false, Ordering::Release);
                false
            }
        }
    }

    /// Returns the filesystem path to the `tinymist` executable used by this client.
    #[must_use]
    pub fn binary(&self) -> &Path {
        &self.binary
    }

    /// Converts a filesystem path into an RFC 8089 `file://` URI suitable for LSP requests.
    ///
    /// Cleanly handles Windows drive paths (`C:\foo\bar.typ` -> `file:///C:/foo/bar.typ`),
    /// Windows extended verbatim prefixes (`\\?\C:\...`), UNC paths, POSIX paths, and
    /// percent-encoding of spaces and reserved characters.
    #[must_use]
    pub fn path_to_file_uri(path: &Path) -> String {
        let raw = path.to_string_lossy();
        let stripped = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
            rest.to_owned()
        } else {
            raw.into_owned()
        };

        let normalized = stripped.replace('\\', "/");

        // UNC path: //server/share/path -> file://server/share/path
        if let Some(unc_rest) = normalized.strip_prefix("//") {
            return format!("file://{}", percent_encode_uri_path(unc_rest));
        }

        // Windows drive path: C:/foo/bar.typ -> file:///C:/foo/bar.typ
        let bytes = normalized.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let drive = &normalized[..2];
            let tail = &normalized[2..];
            let encoded_tail = if tail.is_empty() {
                "/".to_owned()
            } else if tail.starts_with('/') {
                percent_encode_uri_path(tail)
            } else {
                format!("/{}", percent_encode_uri_path(tail))
            };
            return format!("file:///{drive}{encoded_tail}");
        }

        // POSIX absolute path: /foo/bar.typ -> file:///foo/bar.typ
        if normalized.starts_with('/') {
            return format!("file://{}", percent_encode_uri_path(&normalized));
        }

        // Relative fallback
        format!("file:///{}", percent_encode_uri_path(&normalized))
    }

    /// Sends a `textDocument/didOpen` notification for `uri` with Typst source `text`.
    pub fn did_open(&self, uri: &str, text: &str) {
        if let Ok(mut docs) = self.documents.lock() {
            docs.insert(normalize_uri_key(uri), text.to_owned());
        }
        self.send_notification(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "typst",
                    "version": 1,
                    "text": text,
                }
            }),
        );
    }

    /// Sends a full-sync `textDocument/didChange` notification for `uri` at `version`.
    pub fn did_change(&self, uri: &str, version: i32, text: &str) {
        if let Ok(mut docs) = self.documents.lock() {
            docs.insert(normalize_uri_key(uri), text.to_owned());
        }
        self.send_notification(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": uri,
                    "version": version,
                },
                "contentChanges": [{
                    "text": text,
                }],
            }),
        );
    }

    /// Sends a `textDocument/didSave` notification for `uri`.
    pub fn did_save(&self, uri: &str) {
        let cached_text = self
            .documents
            .lock()
            .ok()
            .and_then(|docs| docs.get(&normalize_uri_key(uri)).cloned());
        let params = match cached_text {
            Some(text) => json!({
                "textDocument": { "uri": uri },
                "text": text,
            }),
            None => json!({
                "textDocument": { "uri": uri },
            }),
        };
        self.send_notification("textDocument/didSave", params);
    }

    /// Sends a `textDocument/didClose` notification for `uri` and clears cached document state.
    pub fn did_close(&self, uri: &str) {
        let key = normalize_uri_key(uri);
        if let Ok(mut docs) = self.documents.lock() {
            docs.remove(&key);
        }
        if let Ok(mut diags) = self.diagnostics.lock()
            && diags.remove(&key).is_some()
        {
            self.diagnostics_revision.fetch_add(1, Ordering::AcqRel);
        }
        self.send_notification(
            "textDocument/didClose",
            json!({
                "textDocument": { "uri": uri },
            }),
        );
    }

    /// Returns a monotonically increasing revision counter bumped whenever diagnostics change.
    #[must_use]
    pub fn diagnostics_revision(&self) -> u64 {
        self.diagnostics_revision.load(Ordering::Acquire)
    }

    /// Returns the latest diagnostics published by `tinymist lsp` for `uri`.
    #[must_use]
    pub fn diagnostics_for(&self, uri: &str) -> Vec<LspDiagnosticItem> {
        let key = normalize_uri_key(uri);
        self.diagnostics
            .lock()
            .ok()
            .and_then(|map| map.get(&key).map(|(_, items)| items.clone()))
            .unwrap_or_default()
    }

    /// Returns all currently published diagnostics grouped by document URI (sorted by URI).
    #[must_use]
    pub fn all_diagnostics(&self) -> Vec<(String, Vec<LspDiagnosticItem>)> {
        let Ok(map) = self.diagnostics.lock() else {
            return Vec::new();
        };
        let mut out: Vec<(String, Vec<LspDiagnosticItem>)> = map
            .values()
            .map(|(orig_uri, items)| (orig_uri.clone(), items.clone()))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Requests completion items at `(line, character)` (0-based) for `uri` within `timeout`.
    #[must_use]
    pub fn request_completions(
        &self,
        uri: &str,
        line: u32,
        character: u32,
        timeout: Duration,
    ) -> Vec<LspCompletionItem> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        });
        let Ok(result) = self.send_request("textDocument/completion", params, timeout) else {
            return Vec::new();
        };
        parse_completion_response(&result)
    }

    /// Requests hover documentation at `(line, character)` (0-based) for `uri` within `timeout`.
    #[must_use]
    pub fn request_hover(
        &self,
        uri: &str,
        line: u32,
        character: u32,
        timeout: Duration,
    ) -> Option<LspHoverInfo> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": character },
        });
        let result = self
            .send_request("textDocument/hover", params, timeout)
            .ok()?;
        parse_hover_response(&result)
    }

    /// Requests LSP formatting [`LspTextEdit`] operations for `uri` via `textDocument/formatting`.
    #[must_use]
    pub fn request_formatting_edits(&self, uri: &str, timeout: Duration) -> Vec<LspTextEdit> {
        let params = json!({
            "textDocument": { "uri": uri },
            "options": {
                "tabSize": self.formatter_indent_size,
                "insertSpaces": true,
            },
        });
        let Ok(result) = self.send_request("textDocument/formatting", params, timeout) else {
            return Vec::new();
        };
        parse_text_edits(&result)
    }

    /// Formats `uri` using `textDocument/formatting` and applies the returned edits to the
    /// client's latest synced text for `uri`.
    ///
    /// Returns `None` if `uri` has not been synced via [`did_open`](Self::did_open) /
    /// [`did_change`](Self::did_change) or if the formatting request fails or returns `null`.
    #[must_use]
    pub fn format_document(&self, uri: &str, timeout: Duration) -> Option<String> {
        let source = self
            .documents
            .lock()
            .ok()
            .and_then(|docs| docs.get(&normalize_uri_key(uri)).cloned())?;
        let params = json!({
            "textDocument": { "uri": uri },
            "options": {
                "tabSize": self.formatter_indent_size,
                "insertSpaces": true,
            },
        });
        let result = self
            .send_request("textDocument/formatting", params, timeout)
            .ok()?;
        if result.is_null() {
            return None;
        }
        let edits = parse_text_edits(&result);
        Some(apply_lsp_text_edits(&source, &edits))
    }

    /// Executes a server-side LSP command via `workspace/executeCommand`.
    pub fn execute_command(
        &self,
        command: &str,
        arguments: Vec<Value>,
        timeout: Duration,
    ) -> Result<Value, BackendError> {
        let params = json!({
            "command": command,
            "arguments": arguments,
        });
        self.send_request("workspace/executeCommand", params, timeout)
    }

    /// Pins or unpins the active Tinymist main file via `tinymist.pinMain`.
    pub fn pin_main(&self, file_path: Option<&Path>) -> Result<(), BackendError> {
        let arg = match file_path {
            Some(p) => Value::String(p.to_string_lossy().into_owned()),
            None => Value::Null,
        };
        self.execute_command("tinymist.pinMain", vec![arg], Duration::from_secs(3))?;
        Ok(())
    }

    /// Clears Tinymist's in-memory compilation and package caches via `tinymist.clearCache`.
    pub fn clear_cache(&self) -> Result<(), BackendError> {
        self.execute_command("tinymist.clearCache", Vec::new(), Duration::from_secs(3))?;
        Ok(())
    }

    fn send_notification(&self, method: &str, params: Value) {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        if let Ok(mut guard) = self.stdin.lock()
            && let Some(stdin) = guard.as_mut()
            && let Err(err) = write_lsp_frame(stdin, &payload)
        {
            log::debug!("failed to send LSP notification `{method}`: {err}");
        }
    }

    fn send_request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, BackendError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel::<Value>();
        if let Ok(mut map) = self.pending.lock() {
            map.insert(id, tx);
        }

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let write_result = {
            let Ok(mut guard) = self.stdin.lock() else {
                self.remove_pending(id);
                return Err(BackendError::ProcessSpawn {
                    binary: self.binary.to_string_lossy().into_owned(),
                    source: std::io::Error::other("LSP stdin lock poisoned"),
                });
            };
            let Some(stdin) = guard.as_mut() else {
                self.remove_pending(id);
                return Err(BackendError::ProcessSpawn {
                    binary: self.binary.to_string_lossy().into_owned(),
                    source: std::io::Error::new(ErrorKind::BrokenPipe, "LSP stdin closed"),
                });
            };
            write_lsp_frame(stdin, &payload)
        };

        if let Err(io_err) = write_result {
            self.remove_pending(id);
            return Err(BackendError::ProcessSpawn {
                binary: self.binary.to_string_lossy().into_owned(),
                source: io_err,
            });
        }

        match rx.recv_timeout(timeout) {
            Ok(response) => {
                if let Some(error_obj) = response.get("error") {
                    let message = error_obj
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown JSON-RPC error")
                        .to_owned();
                    let code = error_obj
                        .get("code")
                        .and_then(Value::as_i64)
                        .and_then(|c| i32::try_from(c).ok());
                    return Err(BackendError::CompilationFailed {
                        binary: self.binary.to_string_lossy().into_owned(),
                        code,
                        stderr: format!("LSP `{method}` error: {message}"),
                    });
                }
                Ok(response.get("result").cloned().unwrap_or(Value::Null))
            }
            Err(_) => {
                self.remove_pending(id);
                Err(BackendError::CompilationFailed {
                    binary: self.binary.to_string_lossy().into_owned(),
                    code: None,
                    stderr: format!("LSP `{method}` request timed out or channel closed"),
                })
            }
        }
    }

    fn remove_pending(&self, id: u64) {
        if let Ok(mut map) = self.pending.lock() {
            map.remove(&id);
        }
    }
}

impl Drop for TinymistLspClient {
    fn drop(&mut self) {
        // Best-effort graceful shutdown handshake before killing the child process.
        let shutdown_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let shutdown_req = json!({
            "jsonrpc": "2.0",
            "id": shutdown_id,
            "method": "shutdown",
            "params": null,
        });
        let exit_notif = json!({
            "jsonrpc": "2.0",
            "method": "exit",
            "params": null,
        });
        if let Ok(mut guard) = self.stdin.lock() {
            if let Some(stdin) = guard.as_mut() {
                let _ = write_lsp_frame(stdin, &shutdown_req);
                let _ = write_lsp_frame(stdin, &exit_notif);
            }
            // Drop stdin pipe to signal EOF.
            *guard = None;
        }

        if let Ok(mut guard) = self.child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.alive.store(false, Ordering::Release);

        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Applies a slice of LSP [`LspTextEdit`] replacements to `source`, returning the updated text.
///
/// Positions follow LSP UTF-16 line/column semantics (0-based). Edits are applied from the end
/// of the document backwards so earlier offsets remain unaffected; out-of-bounds positions are
/// safely clamped to line or document boundaries.
#[must_use]
pub fn apply_lsp_text_edits(source: &str, edits: &[LspTextEdit]) -> String {
    if edits.is_empty() {
        return source.to_owned();
    }

    let line_starts = compute_line_starts(source);
    let mut resolved: Vec<(usize, usize, usize, &str)> = edits
        .iter()
        .enumerate()
        .map(|(idx, edit)| {
            let start = lsp_pos_to_byte(source, &line_starts, edit.start_line, edit.start_col);
            let end = lsp_pos_to_byte(source, &line_starts, edit.end_line, edit.end_col).max(start);
            (start, end, idx, edit.new_text.as_str())
        })
        .collect();

    // Sort descending by start offset, then end offset, then original index so earlier
    // insertions at the same position precede later insertions.
    resolved.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });

    let mut out = source.to_owned();
    let mut last_start = usize::MAX;
    for (start, end, _, new_text) in resolved {
        if end <= last_start && start <= end && end <= out.len() {
            out.replace_range(start..end, new_text);
            last_start = start;
        }
    }
    out
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn lsp_pos_to_byte(source: &str, line_starts: &[usize], line: u32, utf16_col: u32) -> usize {
    let line_idx = line as usize;
    let Some(&line_start) = line_starts.get(line_idx) else {
        return source.len();
    };
    let line_end = line_starts
        .get(line_idx + 1)
        .copied()
        .unwrap_or(source.len());
    let line_str = source[line_start..line_end]
        .trim_end_matches('\n')
        .trim_end_matches('\r');

    let target = utf16_col as usize;
    let mut utf16_acc = 0usize;
    for (byte_idx, ch) in line_str.char_indices() {
        if utf16_acc >= target {
            return line_start + byte_idx;
        }
        utf16_acc += ch.len_utf16();
    }
    line_start + line_str.len()
}

/// Serializes `payload` as a `Content-Length`-framed JSON-RPC 2.0 message.
fn write_lsp_frame<W: Write>(writer: &mut W, payload: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(payload)
        .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

/// Reads a single `Content-Length`-framed JSON-RPC 2.0 message with bounded header (16 KiB)
/// and payload (16 MiB) limits.
fn read_lsp_frame<R: BufRead>(reader: &mut R) -> std::io::Result<Option<Value>> {
    let mut header_buf = Vec::with_capacity(128);
    let mut byte = [0u8; 1];

    loop {
        match reader.read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => {
                header_buf.push(byte[0]);
                if header_buf.len() > MAX_HEADER_BYTES {
                    return Err(std::io::Error::new(
                        ErrorKind::InvalidData,
                        "LSP header exceeded 16 KiB safety limit",
                    ));
                }
                if header_buf.ends_with(b"\r\n\r\n") || header_buf.ends_with(b"\n\n") {
                    break;
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }

    let header_str = std::str::from_utf8(&header_buf)
        .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;

    let mut content_length: Option<usize> = None;
    for line in header_str.lines() {
        if let Some((name, val)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("Content-Length")
        {
            let parsed = val.trim().parse::<usize>().map_err(|err| {
                std::io::Error::new(ErrorKind::InvalidData, format!("bad Content-Length: {err}"))
            })?;
            content_length = Some(parsed);
        }
    }

    let Some(len) = content_length else {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "LSP frame missing Content-Length header",
        ));
    };
    if len > MAX_PAYLOAD_BYTES {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            format!("LSP payload length {len} exceeds 16 MiB safety limit"),
        ));
    }

    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;

    let value: Value = serde_json::from_slice(&body)
        .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
    Ok(Some(value))
}

fn dispatch_incoming_message(
    msg: Value,
    stdin: &Arc<Mutex<Option<ChildStdin>>>,
    pending: &PendingMap,
    diagnostics: &DiagnosticsMap,
    diagnostics_revision: &Arc<AtomicU64>,
    config_options: &Value,
) {
    let method = msg.get("method").and_then(Value::as_str);
    let id = msg.get("id");

    match (method, id) {
        // Response to one of our client requests.
        (None, Some(id_val)) => {
            if let Some(num_id) = id_val.as_u64() {
                let waiter = pending.lock().ok().and_then(|mut map| map.remove(&num_id));
                if let Some(tx) = waiter {
                    let _ = tx.send(msg);
                }
            }
        }
        // Server-to-client request: reply politely so Tinymist never stalls.
        (Some(req_method), Some(req_id)) => {
            let reply_result = if req_method == "workspace/configuration" {
                let count = msg
                    .get("params")
                    .and_then(|p| p.get("items"))
                    .and_then(Value::as_array)
                    .map_or(1, Vec::len);
                Value::Array(vec![config_options.clone(); count])
            } else {
                Value::Null
            };
            let reply = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": reply_result,
            });
            if let Ok(mut guard) = stdin.lock()
                && let Some(writer) = guard.as_mut()
            {
                let _ = write_lsp_frame(writer, &reply);
            }
        }
        // Server-to-client notification.
        (Some("textDocument/publishDiagnostics"), None) => {
            if let Some(params) = msg.get("params")
                && let Some(uri) = params.get("uri").and_then(Value::as_str)
            {
                let items = params
                    .get("diagnostics")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(parse_diagnostic_item).collect())
                    .unwrap_or_default();
                let key = normalize_uri_key(uri);
                if let Ok(mut map) = diagnostics.lock() {
                    map.insert(key, (uri.to_owned(), items));
                }
                diagnostics_revision.fetch_add(1, Ordering::AcqRel);
            }
        }
        _ => {}
    }
}

fn build_lsp_initialization_options(config: &TinymistConfig) -> Value {
    let vscode_map = config.to_vscode_settings_map();
    let mut opts = Map::new();
    for (key, value) in vscode_map {
        if let Some(stripped) = key.strip_prefix("tinymist.") {
            opts.insert(stripped.to_owned(), value);
        } else {
            opts.insert(key, value);
        }
    }
    Value::Object(opts)
}

fn parse_diagnostic_item(val: &Value) -> Option<LspDiagnosticItem> {
    let range = val.get("range")?;
    let start = range.get("start")?;
    let end = range.get("end")?;
    let line = start.get("line").and_then(Value::as_u64)? as u32;
    let col = start.get("character").and_then(Value::as_u64)? as u32;
    let end_line = end
        .get("line")
        .and_then(Value::as_u64)
        .unwrap_or(u64::from(line)) as u32;
    let end_col = end
        .get("character")
        .and_then(Value::as_u64)
        .unwrap_or(u64::from(col)) as u32;
    let severity = match val.get("severity").and_then(Value::as_u64) {
        Some(1) => DiagnosticSeverity::Error,
        Some(2) => DiagnosticSeverity::Warning,
        _ => DiagnosticSeverity::Hint,
    };
    let message = val
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let source = val.get("source").and_then(Value::as_str).map(str::to_owned);

    Some(LspDiagnosticItem {
        line,
        col,
        end_line,
        end_col,
        severity,
        message,
        source,
    })
}

fn parse_completion_response(val: &Value) -> Vec<LspCompletionItem> {
    let items_slice = if let Some(arr) = val.as_array() {
        arr.as_slice()
    } else if let Some(arr) = val.get("items").and_then(Value::as_array) {
        arr.as_slice()
    } else {
        return Vec::new();
    };

    items_slice
        .iter()
        .filter_map(|item| {
            let label = item.get("label").and_then(Value::as_str)?.to_owned();
            let kind_num = item.get("kind").and_then(Value::as_u64).unwrap_or(1);
            let kind = completion_kind_label(kind_num).to_owned();
            let detail = item
                .get("detail")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let documentation = item.get("documentation").and_then(extract_markup_or_string);
            let insert_text = item
                .get("insertText")
                .and_then(Value::as_str)
                .or_else(|| {
                    item.get("textEdit")
                        .and_then(|te| te.get("newText"))
                        .and_then(Value::as_str)
                })
                .unwrap_or(&label)
                .to_owned();
            Some(LspCompletionItem {
                label,
                kind,
                detail,
                documentation,
                insert_text,
            })
        })
        .collect()
}

fn completion_kind_label(kind: u64) -> &'static str {
    match kind {
        1 => "Text",
        2 => "Method",
        3 => "Function",
        4 => "Constructor",
        5 => "Field",
        6 => "Variable",
        7 => "Class",
        8 => "Interface",
        9 => "Module",
        10 => "Property",
        11 => "Unit",
        12 => "Value",
        13 => "Enum",
        14 => "Keyword",
        15 => "Snippet",
        16 => "Color",
        17 => "File",
        18 => "Reference",
        19 => "Folder",
        20 => "EnumMember",
        21 => "Constant",
        22 => "Struct",
        23 => "Event",
        24 => "Operator",
        25 => "TypeParameter",
        _ => "Item",
    }
}

fn parse_hover_response(val: &Value) -> Option<LspHoverInfo> {
    if val.is_null() {
        return None;
    }
    let contents_val = val.get("contents")?;
    let contents = extract_hover_contents(contents_val)?;
    if contents.trim().is_empty() {
        return None;
    }
    let range = val.get("range");
    let range_start_line = range
        .and_then(|r| r.get("start"))
        .and_then(|p| p.get("line"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let range_end_line = range
        .and_then(|r| r.get("end"))
        .and_then(|p| p.get("line"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());

    Some(LspHoverInfo {
        contents,
        range_start_line,
        range_end_line,
    })
}

fn extract_markup_or_string(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return Some(s.to_owned());
    }
    val.get("value").and_then(Value::as_str).map(str::to_owned)
}

fn extract_hover_contents(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return Some(s.to_owned());
    }
    if let Some(obj) = val.as_object() {
        if let Some(value) = obj.get("value").and_then(Value::as_str) {
            return Some(value.to_owned());
        }
        return None;
    }
    if let Some(arr) = val.as_array() {
        let parts: Vec<String> = arr.iter().filter_map(extract_markup_or_string).collect();
        if !parts.is_empty() {
            return Some(parts.join("\n\n"));
        }
    }
    None
}

fn parse_text_edits(val: &Value) -> Vec<LspTextEdit> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|edit| {
            let range = edit.get("range")?;
            let start = range.get("start")?;
            let end = range.get("end")?;
            let start_line = start.get("line").and_then(Value::as_u64)? as u32;
            let start_col = start.get("character").and_then(Value::as_u64)? as u32;
            let end_line = end.get("line").and_then(Value::as_u64)? as u32;
            let end_col = end.get("character").and_then(Value::as_u64)? as u32;
            let new_text = edit.get("newText").and_then(Value::as_str)?.to_owned();
            Some(LspTextEdit {
                start_line,
                start_col,
                end_line,
                end_col,
                new_text,
            })
        })
        .collect()
}

fn percent_encode_uri_path(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        let safe =
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~' | b':');
        if safe {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0F) as usize]));
        }
    }
    out
}

/// Normalizes a `file://` URI key so Windows drive-letter casing or `%3A` encoding differences
/// between client-constructed URIs and `tinymist` diagnostic URIs match consistently.
fn normalize_uri_key(uri: &str) -> String {
    let decoded_colon = uri.replace("%3A", ":").replace("%3a", ":");
    if cfg!(windows) {
        decoded_colon.to_ascii_lowercase()
    } else {
        decoded_colon
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use crate::backend::detect_tinymist_binary;

    use super::*;

    #[test]
    fn converts_windows_and_posix_paths_to_valid_file_uris() {
        assert_eq!(
            TinymistLspClient::path_to_file_uri(Path::new(r"C:\foo\bar.typ")),
            "file:///C:/foo/bar.typ"
        );
        assert_eq!(
            TinymistLspClient::path_to_file_uri(Path::new(r"\\?\C:\My Thesis\ch 1.typ")),
            "file:///C:/My%20Thesis/ch%201.typ"
        );
        assert_eq!(
            TinymistLspClient::path_to_file_uri(Path::new("/home/user/paper.typ")),
            "file:///home/user/paper.typ"
        );
        assert_eq!(
            TinymistLspClient::path_to_file_uri(Path::new("/tmp/my doc#1.typ")),
            "file:///tmp/my%20doc%231.typ"
        );
    }

    #[test]
    fn applies_lsp_text_edits_across_multiple_lines_and_unicode() {
        let src = "= Title\nlet x = 1\nα + β\n";
        let edits = vec![
            LspTextEdit {
                start_line: 0,
                start_col: 2,
                end_line: 0,
                end_col: 7,
                new_text: "Introduction".to_owned(),
            },
            LspTextEdit {
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 9,
                new_text: "#let x = 42".to_owned(),
            },
            LspTextEdit {
                start_line: 2,
                start_col: 4,
                end_line: 2,
                end_col: 5,
                new_text: "γ".to_owned(),
            },
        ];

        let formatted = apply_lsp_text_edits(src, &edits);
        assert_eq!(formatted, "= Introduction\n#let x = 42\nα + γ\n");
    }

    #[test]
    fn parses_content_length_framed_lsp_messages_and_enforces_limits() {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": { "capabilities": {} }
        });
        let mut wire = Vec::new();
        write_lsp_frame(&mut wire, &msg).unwrap();

        let mut reader = BufReader::new(Cursor::new(wire));
        let parsed = read_lsp_frame(&mut reader).unwrap().unwrap();
        assert_eq!(parsed["id"], 7);
        assert!(read_lsp_frame(&mut reader).unwrap().is_none());

        // Reject oversized Content-Length cleanly without allocating.
        let huge_header = b"Content-Length: 999999999\r\n\r\n{}";
        let mut bad_reader = BufReader::new(Cursor::new(&huge_header[..]));
        assert!(read_lsp_frame(&mut bad_reader).is_err());
    }

    #[test]
    fn live_tinymist_lsp_roundtrip_if_installed() {
        let Some(tool) = detect_tinymist_binary(None) else {
            return;
        };

        let tmp_dir =
            std::env::temp_dir().join(format!("ecclesia_tinymist_lsp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let doc_path = tmp_dir.join("main.typ");
        let doc_src = "= Hello Typst\n#set text(size: 11pt)\n$ alpha + beta $\n";
        std::fs::write(&doc_path, doc_src).unwrap();

        let gate = NetGate::new(NetworkMode::Offline);
        let config = TinymistConfig::default();
        let client = TinymistLspClient::start(&tool.path, &tmp_dir, &config, &gate).unwrap();
        assert!(client.pid() > 0);
        assert!(client.is_running());
        assert_eq!(client.binary(), tool.path.as_path());

        let uri = TinymistLspClient::path_to_file_uri(&doc_path);
        client.did_open(&uri, doc_src);
        let _ = client.pin_main(Some(&doc_path));
        let _hover = client.request_hover(&uri, 1, 6, Duration::from_secs(2));
        let _completions = client.request_completions(&uri, 1, 4, Duration::from_secs(2));
        client.did_save(&uri);
        client.did_close(&uri);
        drop(client);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
