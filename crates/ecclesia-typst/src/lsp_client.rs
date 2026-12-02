//! Production-grade bidirectional JSON-RPC 2.0 LSP client for `tinymist lsp`.
//!
//! Communicates with a managed `tinymist lsp` child process over standard input/output using
//! `Content-Length` framing, tracks pushed `textDocument/publishDiagnostics`,
//! `tinymist/compileStatus`, and `tinymist/documentOutline` notifications in real time, and
//! supports completions (including snippets & additional edits), Periscope hover documentation,
//! navigation, refactoring, semantic tokens, inlay hints, folding, document symbols, formatting,
//! and `workspace/executeCommand` actions (`tinymist.pinMain`, `tinymist.doClearCache`,
//! `tinymist.getResources`, `tinymist.getWorkspaceLabels`, `tinymist.getDocumentTrace`,
//! `tinymist.getServerInfo`).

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
use crate::config::{HoverPeriscopeMode, TinymistConfig};

/// Maximum accepted LSP header block size (16 KiB).
const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Maximum accepted LSP JSON-RPC payload size (16 MiB).
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

/// Tinymist LSP server command identifier for clearing compilation and package caches.
pub const TINYMIST_CLEAR_CACHE_COMMAND: &str = "tinymist.doClearCache";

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
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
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
    /// Whether `insert_text` uses LSP snippet syntax (`insertTextFormat == 2`).
    #[serde(default)]
    pub is_snippet: bool,
    /// Optional auxiliary document edits (such as auto-imports) to apply alongside insertion.
    #[serde(default)]
    pub additional_text_edits: Vec<LspTextEdit>,
}

/// Hover documentation returned by `tinymist lsp` for `textDocument/hover`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspHoverInfo {
    /// Clean human-readable hover text with inline base64 Periscope SVG images stripped.
    pub contents: String,
    /// Original raw Markdown returned by the server (including any Periscope image tags).
    #[serde(default)]
    pub markdown: String,
    /// Extracted `data:image/svg+xml;...` URI from a Tinymist Periscope preview image, if present.
    #[serde(default)]
    pub periscope_svg_uri: Option<String>,
    /// Optional 0-based start line of the hovered token range.
    pub range_start_line: Option<u32>,
    /// Optional 0-based end line of the hovered token range.
    pub range_end_line: Option<u32>,
}

/// A single LSP `TextEdit` describing a range replacement in a document.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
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

/// A target file URI and 0-based range returned by definition or reference queries.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspLocation {
    /// Target document URI.
    pub uri: String,
    /// 0-based start line.
    pub start_line: u32,
    /// 0-based start column (UTF-16 code units).
    pub start_col: u32,
    /// 0-based end line.
    pub end_line: u32,
    /// 0-based end column (UTF-16 code units).
    pub end_col: u32,
}

/// A code action or quick-fix returned by `textDocument/codeAction`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspCodeAction {
    /// Human-readable title displayed to the user.
    pub title: String,
    /// Optional LSP code action kind (for example `"quickfix"` or `"refactor.rewrite"`).
    pub kind: Option<String>,
    /// Whether the server marked this action as preferred.
    #[serde(default)]
    pub is_preferred: bool,
    /// Workspace text edits grouped by document URI.
    #[serde(default)]
    pub edits: Vec<(String, Vec<LspTextEdit>)>,
    /// Optional command identifier to execute via `workspace/executeCommand`.
    pub command: Option<String>,
    /// Optional JSON arguments for `command`.
    #[serde(default)]
    pub command_arguments: Vec<Value>,
}

/// An inline type or parameter hint returned by `textDocument/inlayHint`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspInlayHint {
    /// 0-based line where the hint is anchored.
    pub line: u32,
    /// 0-based column (UTF-16 code units) where the hint is anchored.
    pub col: u32,
    /// Rendered hint label text.
    pub label: String,
    /// Optional LSP inlay hint kind (`1` = Type, `2` = Parameter).
    pub kind: Option<u32>,
    /// Whether to render visual padding before the hint.
    #[serde(default)]
    pub padding_left: bool,
    /// Whether to render visual padding after the hint.
    #[serde(default)]
    pub padding_right: bool,
    /// Optional tooltip explanation for the hint.
    pub tooltip: Option<String>,
}

/// A decoded semantic highlighting token from `textDocument/semanticTokens/full`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspSemanticToken {
    /// 0-based absolute line index.
    pub line: u32,
    /// 0-based absolute start column (UTF-16 code units).
    pub start_col: u32,
    /// Token length in UTF-16 code units.
    pub length: u32,
    /// Index into the semantic token legend's `tokenTypes` array.
    pub token_type: u32,
    /// Bitmask of indices into the semantic token legend's `tokenModifiers` array.
    pub modifiers: u32,
}

/// A document color swatch returned by `textDocument/documentColor`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct LspColorInfo {
    /// 0-based start line of the color literal.
    pub start_line: u32,
    /// 0-based start column (UTF-16 code units).
    pub start_col: u32,
    /// 0-based end line of the color literal.
    pub end_line: u32,
    /// 0-based end column (UTF-16 code units).
    pub end_col: u32,
    /// Red channel in `0.0..=1.0`.
    pub red: f32,
    /// Green channel in `0.0..=1.0`.
    pub green: f32,
    /// Blue channel in `0.0..=1.0`.
    pub blue: f32,
    /// Alpha channel in `0.0..=1.0`.
    pub alpha: f32,
}

/// A clickable link range returned by `textDocument/documentLink`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspDocumentLink {
    /// 0-based start line.
    pub start_line: u32,
    /// 0-based start column (UTF-16 code units).
    pub start_col: u32,
    /// 0-based end line.
    pub end_line: u32,
    /// 0-based end column (UTF-16 code units).
    pub end_col: u32,
    /// Optional target URI or path.
    pub target: Option<String>,
    /// Optional hover tooltip for the link.
    pub tooltip: Option<String>,
}

/// A collapsible code or heading region returned by `textDocument/foldingRange`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspFoldingRange {
    /// 0-based first line of the foldable region.
    pub start_line: u32,
    /// Optional 0-based start column.
    pub start_col: Option<u32>,
    /// 0-based last line of the foldable region.
    pub end_line: u32,
    /// Optional 0-based end column.
    pub end_col: Option<u32>,
    /// Optional folding range kind (e.g. `"comment"`, `"imports"`, `"region"`).
    pub kind: Option<String>,
}

/// A hierarchical document symbol returned by `textDocument/documentSymbol`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspDocumentSymbol {
    /// Display name of the symbol.
    pub name: String,
    /// Optional extra detail (such as function signature or heading level).
    pub detail: Option<String>,
    /// LSP `SymbolKind` numeric tag.
    pub kind: u32,
    /// 0-based start line of the enclosing symbol range.
    pub start_line: u32,
    /// 0-based start column of the enclosing symbol range.
    pub start_col: u32,
    /// 0-based end line of the enclosing symbol range.
    pub end_line: u32,
    /// 0-based end column of the enclosing symbol range.
    pub end_col: u32,
    /// 0-based start line of the symbol identifier selection range.
    pub selection_start_line: u32,
    /// 0-based start column of the symbol identifier selection range.
    pub selection_start_col: u32,
    /// Nested child symbols.
    #[serde(default)]
    pub children: Vec<LspDocumentSymbol>,
}

/// A single parameter descriptor inside [`LspSignatureInformation`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspSignatureParameter {
    /// Parameter label text (or sliced label substring from the signature label).
    pub label: String,
    /// Optional Markdown or plain-text parameter documentation.
    pub documentation: Option<String>,
}

/// A callable signature candidate inside [`LspSignatureHelp`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspSignatureInformation {
    /// Full callable signature label.
    pub label: String,
    /// Optional Markdown or plain-text documentation for the callable.
    pub documentation: Option<String>,
    /// Ordered parameter metadata.
    #[serde(default)]
    pub parameters: Vec<LspSignatureParameter>,
    /// Optional active parameter override for this signature.
    pub active_parameter: Option<u32>,
}

/// Signature help returned by `textDocument/signatureHelp`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspSignatureHelp {
    /// One or more candidate signatures.
    pub signatures: Vec<LspSignatureInformation>,
    /// 0-based index of the active signature.
    pub active_signature: u32,
    /// 0-based index of the active parameter.
    pub active_parameter: u32,
}

/// A workspace-wide Typst `<label>` returned by `tinymist.getWorkspaceLabels`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspWorkspaceLabel {
    /// Label name (without surrounding angle brackets).
    pub name: String,
    /// Optional document URI or filesystem path containing the label.
    pub uri: Option<String>,
    /// Optional 0-based line of the label definition.
    pub line: Option<u32>,
    /// Optional 0-based column of the label definition.
    pub col: Option<u32>,
    /// Optional label kind or detail (e.g. `"heading"`, `"figure"`, `"bib"`).
    pub kind: Option<String>,
}

/// Compilation status pushed asynchronously via `tinymist/compileStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspCompileStatus {
    /// Status string (e.g. `"compiling"`, `"compileSuccess"`, `"compileError"`).
    pub status: String,
    /// Optional active document path reported by Tinymist.
    pub path: Option<String>,
    /// Optional rendered page count.
    pub page_count: Option<u32>,
    /// Optional word count from Tinymist's words-count payload.
    pub words_count: Option<u32>,
    /// Optional character count from Tinymist's words-count payload.
    pub chars_count: Option<u32>,
}

/// A heading node pushed asynchronously via `tinymist/documentOutline`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LspOutlineItem {
    /// Heading title text.
    pub title: String,
    /// Optional Typst source span identifier.
    pub span: Option<String>,
    /// Optional document URI containing this heading.
    pub uri: Option<String>,
    /// Optional 0-based source line number.
    pub line: Option<u32>,
    /// Optional 0-based source column number.
    pub col: Option<u32>,
    /// Nested child outline headings.
    #[serde(default)]
    pub children: Vec<LspOutlineItem>,
}

type PendingMap = Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>;
type DiagnosticsMap = Arc<Mutex<HashMap<String, (String, Vec<LspDiagnosticItem>)>>>;
type CompileStatusSlot = Arc<Mutex<Option<LspCompileStatus>>>;
type OutlineSlot = Arc<Mutex<Vec<LspOutlineItem>>>;
type SharedConfigOptions = Arc<Mutex<Value>>;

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
    compile_status: CompileStatusSlot,
    outline: OutlineSlot,
    config_options: SharedConfigOptions,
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
        let compile_status: CompileStatusSlot = Arc::new(Mutex::new(None));
        let outline: OutlineSlot = Arc::new(Mutex::new(Vec::new()));
        let config_options: SharedConfigOptions = Arc::new(Mutex::new(init_options.clone()));
        let alive = Arc::new(AtomicBool::new(true));

        let reader_stdin = Arc::clone(&stdin_shared);
        let reader_pending = Arc::clone(&pending);
        let reader_diagnostics = Arc::clone(&diagnostics);
        let reader_rev = Arc::clone(&diagnostics_revision);
        let reader_compile_status = Arc::clone(&compile_status);
        let reader_outline = Arc::clone(&outline);
        let reader_config_options = Arc::clone(&config_options);
        let reader_alive = Arc::clone(&alive);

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
                                &reader_compile_status,
                                &reader_outline,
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
            compile_status,
            outline,
            config_options,
            documents: Mutex::new(HashMap::new()),
            reader_thread,
        };

        let root_uri = Self::path_to_file_uri(workspace_root);
        let workspace_name = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace");

        let init_params = build_initialize_params(&root_uri, workspace_name, init_options);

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

    /// Sends an incremental `textDocument/didChange` notification replacing a 0-based UTF-16 range.
    #[allow(clippy::too_many_arguments)]
    pub fn did_change_incremental(
        &self,
        uri: &str,
        version: i32,
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
        text: &str,
    ) {
        if let Ok(mut docs) = self.documents.lock()
            && let Some(existing) = docs.get_mut(&normalize_uri_key(uri))
        {
            let edit = LspTextEdit {
                start_line,
                start_col,
                end_line,
                end_col,
                new_text: text.to_owned(),
            };
            *existing = apply_lsp_text_edits(existing, &[edit]);
        }
        self.send_notification(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": uri,
                    "version": version,
                },
                "contentChanges": [{
                    "range": {
                        "start": { "line": start_line, "character": start_col },
                        "end": { "line": end_line, "character": end_col },
                    },
                    "text": text,
                }],
            }),
        );
    }

    /// Pushes updated Tinymist configuration via `workspace/didChangeConfiguration`.
    pub fn update_configuration(&self, settings: Value) {
        if let Ok(mut cfg) = self.config_options.lock() {
            *cfg = settings.clone();
        }
        self.send_notification(
            "workspace/didChangeConfiguration",
            json!({ "settings": settings }),
        );
    }

    /// Notifies Tinymist before renaming a workspace file via `workspace/willRenameFiles`.
    pub fn notify_will_rename_files(&self, old_uri: &str, new_uri: &str) {
        self.send_notification(
            "workspace/willRenameFiles",
            json!({
                "files": [{
                    "oldUri": old_uri,
                    "newUri": new_uri,
                }],
            }),
        );
    }

    /// Requests workspace edits from Tinymist before renaming a file via `workspace/willRenameFiles`
    /// so `#import` / `#include` paths across the workspace update automatically.
    #[must_use]
    pub fn request_will_rename_files(
        &self,
        old_uri: &str,
        new_uri: &str,
        timeout: Duration,
    ) -> Vec<(String, Vec<LspTextEdit>)> {
        let params = json!({
            "files": [{
                "oldUri": old_uri,
                "newUri": new_uri,
            }],
        });
        match self.send_request("workspace/willRenameFiles", params, timeout) {
            Ok(result) => parse_workspace_edit(&result),
            Err(_) => {
                // Fall back to notification if the server does not handle it as a request.
                self.notify_will_rename_files(old_uri, new_uri);
                Vec::new()
            }
        }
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

    /// Returns the latest compilation status pushed by Tinymist via `tinymist/compileStatus`.
    #[must_use]
    pub fn latest_compile_status(&self) -> Option<LspCompileStatus> {
        self.compile_status
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// Returns the latest document outline pushed by Tinymist via `tinymist/documentOutline`.
    #[must_use]
    pub fn latest_outline(&self) -> Vec<LspOutlineItem> {
        self.outline
            .lock()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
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

    /// Requests go-to-definition at `(line, col)` (0-based) for `uri` via `textDocument/definition`.
    #[must_use]
    pub fn request_definition(
        &self,
        uri: &str,
        line: u32,
        col: u32,
        timeout: Duration,
    ) -> Option<LspLocation> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": col },
        });
        let result = self
            .send_request("textDocument/definition", params, timeout)
            .ok()?;
        parse_locations(&result).into_iter().next()
    }

    /// Requests all symbol references at `(line, col)` (0-based) via `textDocument/references`.
    #[must_use]
    pub fn request_references(
        &self,
        uri: &str,
        line: u32,
        col: u32,
        timeout: Duration,
    ) -> Vec<LspLocation> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": col },
            "context": { "includeDeclaration": true },
        });
        let Ok(result) = self.send_request("textDocument/references", params, timeout) else {
            return Vec::new();
        };
        parse_locations(&result)
    }

    /// Requests a workspace-wide symbol rename at `(line, col)` via `textDocument/rename`.
    #[must_use]
    pub fn request_rename(
        &self,
        uri: &str,
        line: u32,
        col: u32,
        new_name: &str,
        timeout: Duration,
    ) -> Vec<(String, Vec<LspTextEdit>)> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": col },
            "newName": new_name,
        });
        let Ok(result) = self.send_request("textDocument/rename", params, timeout) else {
            return Vec::new();
        };
        parse_workspace_edit(&result)
    }

    /// Requests code actions and quick-fixes for a 0-based range via `textDocument/codeAction`.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn request_code_actions(
        &self,
        uri: &str,
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
        timeout: Duration,
    ) -> Vec<LspCodeAction> {
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": start_line, "character": start_col },
                "end": { "line": end_line, "character": end_col },
            },
            "context": {
                "diagnostics": [],
            },
        });
        let Ok(result) = self.send_request("textDocument/codeAction", params, timeout) else {
            return Vec::new();
        };
        parse_code_actions(&result)
    }

    /// Requests inline type/parameter hints across lines `start_line..=end_line` via `textDocument/inlayHint`.
    #[must_use]
    pub fn request_inlay_hints(
        &self,
        uri: &str,
        start_line: u32,
        end_line: u32,
        timeout: Duration,
    ) -> Vec<LspInlayHint> {
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": start_line, "character": 0 },
                "end": { "line": end_line, "character": u32::MAX / 2 },
            },
        });
        let Ok(result) = self.send_request("textDocument/inlayHint", params, timeout) else {
            return Vec::new();
        };
        parse_inlay_hints(&result)
    }

    /// Requests full-document decoded semantic tokens via `textDocument/semanticTokens/full`.
    #[must_use]
    pub fn request_semantic_tokens(&self, uri: &str, timeout: Duration) -> Vec<LspSemanticToken> {
        let params = json!({
            "textDocument": { "uri": uri },
        });
        let Ok(result) = self.send_request("textDocument/semanticTokens/full", params, timeout)
        else {
            return Vec::new();
        };
        parse_semantic_tokens(&result)
    }

    /// Requests inline color swatches via `textDocument/documentColor`.
    #[must_use]
    pub fn request_document_colors(&self, uri: &str, timeout: Duration) -> Vec<LspColorInfo> {
        let params = json!({
            "textDocument": { "uri": uri },
        });
        let Ok(result) = self.send_request("textDocument/documentColor", params, timeout) else {
            return Vec::new();
        };
        parse_document_colors(&result)
    }

    /// Requests clickable document links via `textDocument/documentLink`.
    #[must_use]
    pub fn request_document_links(&self, uri: &str, timeout: Duration) -> Vec<LspDocumentLink> {
        let params = json!({
            "textDocument": { "uri": uri },
        });
        let Ok(result) = self.send_request("textDocument/documentLink", params, timeout) else {
            return Vec::new();
        };
        parse_document_links(&result)
    }

    /// Requests collapsible folding ranges via `textDocument/foldingRange`.
    #[must_use]
    pub fn request_folding_ranges(&self, uri: &str, timeout: Duration) -> Vec<LspFoldingRange> {
        let params = json!({
            "textDocument": { "uri": uri },
        });
        let Ok(result) = self.send_request("textDocument/foldingRange", params, timeout) else {
            return Vec::new();
        };
        parse_folding_ranges(&result)
    }

    /// Requests hierarchical document symbols via `textDocument/documentSymbol`.
    #[must_use]
    pub fn request_document_symbols(&self, uri: &str, timeout: Duration) -> Vec<LspDocumentSymbol> {
        let params = json!({
            "textDocument": { "uri": uri },
        });
        let Ok(result) = self.send_request("textDocument/documentSymbol", params, timeout) else {
            return Vec::new();
        };
        parse_document_symbols(&result)
    }

    /// Requests callable signature help at `(line, col)` via `textDocument/signatureHelp`.
    #[must_use]
    pub fn request_signature_help(
        &self,
        uri: &str,
        line: u32,
        col: u32,
        timeout: Duration,
    ) -> Option<LspSignatureHelp> {
        let params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": line, "character": col },
        });
        let result = self
            .send_request("textDocument/signatureHelp", params, timeout)
            .ok()?;
        parse_signature_help(&result)
    }

    /// Requests smart newline continuation edits at `(line, col)` via `experimental/onEnter`.
    #[must_use]
    pub fn request_on_enter(
        &self,
        uri: &str,
        line: u32,
        col: u32,
        timeout: Duration,
    ) -> Vec<LspTextEdit> {
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": line, "character": col },
                "end": { "line": line, "character": col },
            },
        });
        let Ok(result) = self.send_request("experimental/onEnter", params, timeout) else {
            return Vec::new();
        };
        parse_text_edits(&result)
    }

    /// Requests range formatting edits via `textDocument/rangeFormatting`.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn request_range_formatting(
        &self,
        uri: &str,
        start_line: u32,
        start_col: u32,
        end_line: u32,
        end_col: u32,
        timeout: Duration,
    ) -> Vec<LspTextEdit> {
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": start_line, "character": start_col },
                "end": { "line": end_line, "character": end_col },
            },
            "options": {
                "tabSize": self.formatter_indent_size,
                "insertSpaces": true,
            },
        });
        let Ok(result) = self.send_request("textDocument/rangeFormatting", params, timeout) else {
            return Vec::new();
        };
        parse_text_edits(&result)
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

    /// Clears Tinymist's in-memory compilation and package caches via `tinymist.doClearCache`.
    pub fn clear_cache(&self) -> Result<(), BackendError> {
        self.execute_command(
            TINYMIST_CLEAR_CACHE_COMMAND,
            Vec::new(),
            Duration::from_secs(3),
        )?;
        Ok(())
    }

    /// Queries Tinymist's built-in resource endpoint (`tinymist.getResources`), such as
    /// `"/symbols"` or `"/package/by-namespace"`.
    #[must_use]
    pub fn request_resources(&self, resource_path: &str, timeout: Duration) -> Option<Value> {
        let result = self
            .execute_command(
                "tinymist.getResources",
                vec![Value::String(resource_path.to_owned())],
                timeout,
            )
            .ok()?;
        if result.is_null() { None } else { Some(result) }
    }

    /// Queries all indexed workspace labels via `tinymist.getWorkspaceLabels`.
    #[must_use]
    pub fn request_workspace_labels(&self, timeout: Duration) -> Vec<LspWorkspaceLabel> {
        let Ok(result) = self.execute_command("tinymist.getWorkspaceLabels", Vec::new(), timeout)
        else {
            return Vec::new();
        };
        parse_workspace_labels(&result)
    }

    /// Requests a compilation trace string for `uri` via `tinymist.getDocumentTrace`.
    #[must_use]
    pub fn request_document_trace(&self, uri: &str, timeout: Duration) -> Option<String> {
        let result = self
            .execute_command(
                "tinymist.getDocumentTrace",
                vec![Value::String(uri.to_owned())],
                timeout,
            )
            .ok()?;
        parse_document_trace(&result)
    }

    /// Requests live Tinymist server diagnostics and metadata via `tinymist.getServerInfo`.
    #[must_use]
    pub fn request_server_info(&self, timeout: Duration) -> Option<Value> {
        let result = self
            .execute_command("tinymist.getServerInfo", Vec::new(), timeout)
            .ok()?;
        if result.is_null() { None } else { Some(result) }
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

#[allow(clippy::too_many_arguments)]
fn dispatch_incoming_message(
    msg: Value,
    stdin: &Arc<Mutex<Option<ChildStdin>>>,
    pending: &PendingMap,
    diagnostics: &DiagnosticsMap,
    diagnostics_revision: &Arc<AtomicU64>,
    compile_status: &CompileStatusSlot,
    outline: &OutlineSlot,
    config_options: &SharedConfigOptions,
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
                let current_cfg = config_options
                    .lock()
                    .ok()
                    .map(|c| c.clone())
                    .unwrap_or(Value::Object(Map::new()));
                Value::Array(vec![current_cfg; count])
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
        (Some("tinymist/compileStatus"), None) => {
            if let Some(params) = msg.get("params")
                && let Some(status) = parse_compile_status(params)
                && let Ok(mut slot) = compile_status.lock()
            {
                *slot = Some(status);
            }
        }
        (Some("tinymist/documentOutline"), None) => {
            if let Some(params) = msg.get("params") {
                let items = parse_document_outline(params);
                if let Ok(mut slot) = outline.lock() {
                    *slot = items;
                }
            }
        }
        _ => {}
    }
}

fn build_initialize_params(root_uri: &str, workspace_name: &str, init_options: Value) -> Value {
    json!({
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
                "fileOperations": {
                    "willRename": true,
                },
            },
            "textDocument": {
                "synchronization": {
                    "didSave": true,
                    "willSave": false,
                    "willSaveWaitUntil": false,
                },
                "completion": {
                    "completionItem": {
                        "snippetSupport": true,
                        "insertReplaceSupport": true,
                        "documentationFormat": ["markdown", "plaintext"],
                    },
                },
                "hover": {
                    "contentFormat": ["markdown", "plaintext"],
                },
                "signatureHelp": {
                    "signatureInformation": {
                        "documentationFormat": ["markdown", "plaintext"],
                    },
                },
                "definition": {
                    "linkSupport": true,
                },
                "references": {},
                "documentSymbol": {
                    "hierarchicalDocumentSymbolSupport": true,
                },
                "codeAction": {
                    "codeActionLiteralSupport": {
                        "codeActionKind": {
                            "valueSet": [
                                "",
                                "quickfix",
                                "refactor",
                                "refactor.extract",
                                "refactor.inline",
                                "refactor.rewrite",
                                "source",
                                "source.organizeImports",
                            ],
                        },
                    },
                },
                "colorProvider": {},
                "documentLink": {
                    "tooltipSupport": true,
                },
                "formatting": {
                    "dynamicRegistration": false,
                },
                "rangeFormatting": {
                    "dynamicRegistration": false,
                },
                "rename": {
                    "prepareSupport": true,
                },
                "foldingRange": {},
                "inlayHint": {},
                "semanticTokens": {
                    "dynamicRegistration": false,
                    "requests": {
                        "full": true,
                        "range": false,
                    },
                    "tokenTypes": [
                        "comment",
                        "string",
                        "keyword",
                        "operator",
                        "number",
                        "function",
                        "decorator",
                        "bool",
                        "punctuation",
                        "escape",
                        "link",
                        "raw",
                        "label",
                        "ref",
                        "heading",
                        "marker",
                        "term",
                        "pol",
                        "error",
                        "text",
                    ],
                    "tokenModifiers": [
                        "strong",
                        "emph",
                        "math",
                        "readonly",
                        "static",
                        "defaultLibrary",
                    ],
                    "formats": ["relative"],
                },
                "publishDiagnostics": {
                    "relatedInformation": true,
                },
            },
        },
        "initializationOptions": init_options,
    })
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
    if matches!(config.hover_periscope, HoverPeriscopeMode::Enable) {
        opts.insert(
            "hoverPeriscope".to_owned(),
            Value::String("enable".to_owned()),
        );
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
            let is_snippet = item
                .get("insertTextFormat")
                .and_then(Value::as_u64)
                .is_some_and(|fmt| fmt == 2);
            let additional_text_edits = item
                .get("additionalTextEdits")
                .map(parse_text_edits)
                .unwrap_or_default();
            Some(LspCompletionItem {
                label,
                kind,
                detail,
                documentation,
                insert_text,
                is_snippet,
                additional_text_edits,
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
    let markdown = extract_hover_contents(contents_val)?;
    let (periscope_svg_uri, contents) = extract_periscope_svg_and_strip(&markdown);
    if contents.trim().is_empty() && periscope_svg_uri.is_none() {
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
        markdown,
        periscope_svg_uri,
        range_start_line,
        range_end_line,
    })
}

/// Extracts the first Markdown inline Periscope SVG data URI (`![...](data:image/svg+xml;...)`)
/// and returns `(Option<svg_data_uri>, stripped_human_text)`.
fn extract_periscope_svg_and_strip(markdown: &str) -> (Option<String>, String) {
    let mut svg_uri: Option<String> = None;
    let mut cleaned = String::with_capacity(markdown.len());
    let mut cursor = 0usize;

    while let Some(rel_bang) = markdown[cursor..].find("![") {
        let bang_idx = cursor + rel_bang;
        let after_bang = &markdown[bang_idx + 2..];
        let Some(rel_mid) = after_bang.find("](") else {
            break;
        };
        let alt_text = &after_bang[..rel_mid];
        if alt_text.contains('\n') {
            cleaned.push_str(&markdown[cursor..bang_idx + 2]);
            cursor = bang_idx + 2;
            continue;
        }
        let url_start = bang_idx + 2 + rel_mid + 2;
        let after_url_start = &markdown[url_start..];
        let Some(rel_close) = after_url_start.find(')') else {
            break;
        };
        let url = after_url_start[..rel_close].trim();
        let tag_end = url_start + rel_close + 1;

        if url.starts_with("data:image/svg+xml") {
            cleaned.push_str(&markdown[cursor..bang_idx]);
            if svg_uri.is_none() {
                svg_uri = Some(url.to_owned());
            }
            cursor = tag_end;
        } else {
            cleaned.push_str(&markdown[cursor..tag_end]);
            cursor = tag_end;
        }
    }
    cleaned.push_str(&markdown[cursor..]);

    // Collapse runs of 3+ newlines left behind after stripping image blocks.
    let mut normalized = String::with_capacity(cleaned.len());
    let mut consecutive_newlines = 0u32;
    for ch in cleaned.chars() {
        if ch == '\n' {
            consecutive_newlines += 1;
            if consecutive_newlines <= 2 {
                normalized.push(ch);
            }
        } else {
            consecutive_newlines = 0;
            normalized.push(ch);
        }
    }

    (svg_uri, normalized.trim().to_owned())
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

fn parse_range(range: &Value) -> Option<(u32, u32, u32, u32)> {
    let start = range.get("start")?;
    let end = range.get("end")?;
    let start_line = start.get("line").and_then(Value::as_u64)? as u32;
    let start_col = start.get("character").and_then(Value::as_u64)? as u32;
    let end_line = end.get("line").and_then(Value::as_u64)? as u32;
    let end_col = end.get("character").and_then(Value::as_u64)? as u32;
    Some((start_line, start_col, end_line, end_col))
}

fn parse_text_edits(val: &Value) -> Vec<LspTextEdit> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|edit| {
            let (start_line, start_col, end_line, end_col) = parse_range(edit.get("range")?)?;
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

fn parse_single_location(val: &Value) -> Option<LspLocation> {
    // Support both LSP `Location` (`uri` + `range`) and `LocationLink` (`targetUri` + `targetSelectionRange`/`targetRange`).
    if let Some(uri) = val.get("uri").and_then(Value::as_str) {
        let (start_line, start_col, end_line, end_col) = parse_range(val.get("range")?)?;
        return Some(LspLocation {
            uri: uri.to_owned(),
            start_line,
            start_col,
            end_line,
            end_col,
        });
    }
    let uri = val.get("targetUri").and_then(Value::as_str)?;
    let range = val
        .get("targetSelectionRange")
        .or_else(|| val.get("targetRange"))?;
    let (start_line, start_col, end_line, end_col) = parse_range(range)?;
    Some(LspLocation {
        uri: uri.to_owned(),
        start_line,
        start_col,
        end_line,
        end_col,
    })
}

fn parse_locations(val: &Value) -> Vec<LspLocation> {
    if val.is_null() {
        return Vec::new();
    }
    if let Some(arr) = val.as_array() {
        return arr.iter().filter_map(parse_single_location).collect();
    }
    parse_single_location(val).into_iter().collect()
}

fn parse_workspace_edit(val: &Value) -> Vec<(String, Vec<LspTextEdit>)> {
    let mut grouped: HashMap<String, Vec<LspTextEdit>> = HashMap::new();

    if let Some(changes) = val.get("changes").and_then(Value::as_object) {
        for (uri, edits_val) in changes {
            let edits = parse_text_edits(edits_val);
            if !edits.is_empty() {
                grouped.entry(uri.clone()).or_default().extend(edits);
            }
        }
    }

    if let Some(doc_changes) = val.get("documentChanges").and_then(Value::as_array) {
        for change in doc_changes {
            if let Some(uri) = change
                .get("textDocument")
                .and_then(|td| td.get("uri"))
                .and_then(Value::as_str)
                && let Some(edits_val) = change.get("edits")
            {
                let edits = parse_text_edits(edits_val);
                if !edits.is_empty() {
                    grouped.entry(uri.to_owned()).or_default().extend(edits);
                }
            }
        }
    }

    let mut out: Vec<(String, Vec<LspTextEdit>)> = grouped.into_iter().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn parse_code_actions(val: &Value) -> Vec<LspCodeAction> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let title = item.get("title").and_then(Value::as_str)?.to_owned();
            let kind = item.get("kind").and_then(Value::as_str).map(str::to_owned);
            let is_preferred = item
                .get("isPreferred")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let edits = item
                .get("edit")
                .map(parse_workspace_edit)
                .unwrap_or_default();

            // Support both CodeAction.command object and bare LSP Command entries.
            let (command, command_arguments) =
                if let Some(cmd_obj) = item.get("command").and_then(Value::as_object) {
                    let cmd = cmd_obj
                        .get("command")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let args = cmd_obj
                        .get("arguments")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    (cmd, args)
                } else if let Some(cmd_str) = item.get("command").and_then(Value::as_str) {
                    let args = item
                        .get("arguments")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    (Some(cmd_str.to_owned()), args)
                } else {
                    (None, Vec::new())
                };

            Some(LspCodeAction {
                title,
                kind,
                is_preferred,
                edits,
                command,
                command_arguments,
            })
        })
        .collect()
}

fn parse_inlay_hints(val: &Value) -> Vec<LspInlayHint> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let pos = item.get("position")?;
            let line = pos.get("line").and_then(Value::as_u64)? as u32;
            let col = pos.get("character").and_then(Value::as_u64)? as u32;
            let label = match item.get("label")? {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|part| part.get("value").and_then(Value::as_str))
                    .collect::<String>(),
                _ => return None,
            };
            let kind = item
                .get("kind")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let padding_left = item
                .get("paddingLeft")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let padding_right = item
                .get("paddingRight")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let tooltip = item.get("tooltip").and_then(extract_markup_or_string);
            Some(LspInlayHint {
                line,
                col,
                label,
                kind,
                padding_left,
                padding_right,
                tooltip,
            })
        })
        .collect()
}

/// Decodes LSP delta-encoded `semanticTokens` integer stream into absolute [`LspSemanticToken`]s.
#[must_use]
pub fn decode_semantic_tokens_data(data: &[u32]) -> Vec<LspSemanticToken> {
    let mut out = Vec::with_capacity(data.len() / 5);
    let mut line = 0u32;
    let mut start_col = 0u32;

    for chunk in data.as_chunks::<5>().0 {
        let delta_line = chunk[0];
        let delta_start = chunk[1];
        let length = chunk[2];
        let token_type = chunk[3];
        let modifiers = chunk[4];

        line = line.saturating_add(delta_line);
        start_col = if delta_line == 0 {
            start_col.saturating_add(delta_start)
        } else {
            delta_start
        };

        out.push(LspSemanticToken {
            line,
            start_col,
            length,
            token_type,
            modifiers,
        });
    }
    out
}

fn parse_semantic_tokens(val: &Value) -> Vec<LspSemanticToken> {
    let Some(arr) = val.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let raw: Vec<u32> = arr
        .iter()
        .filter_map(|n| n.as_u64().and_then(|v| u32::try_from(v).ok()))
        .collect();
    decode_semantic_tokens_data(&raw)
}

fn parse_document_colors(val: &Value) -> Vec<LspColorInfo> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let (start_line, start_col, end_line, end_col) = parse_range(item.get("range")?)?;
            let color = item.get("color")?;
            let red = color.get("red").and_then(Value::as_f64)? as f32;
            let green = color.get("green").and_then(Value::as_f64)? as f32;
            let blue = color.get("blue").and_then(Value::as_f64)? as f32;
            let alpha = color.get("alpha").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            Some(LspColorInfo {
                start_line,
                start_col,
                end_line,
                end_col,
                red,
                green,
                blue,
                alpha,
            })
        })
        .collect()
}

fn parse_document_links(val: &Value) -> Vec<LspDocumentLink> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let (start_line, start_col, end_line, end_col) = parse_range(item.get("range")?)?;
            let target = item
                .get("target")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let tooltip = item
                .get("tooltip")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(LspDocumentLink {
                start_line,
                start_col,
                end_line,
                end_col,
                target,
                tooltip,
            })
        })
        .collect()
}

fn parse_folding_ranges(val: &Value) -> Vec<LspFoldingRange> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let start_line = item.get("startLine").and_then(Value::as_u64)? as u32;
            let end_line = item.get("endLine").and_then(Value::as_u64)? as u32;
            let start_col = item
                .get("startCharacter")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let end_col = item
                .get("endCharacter")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let kind = item.get("kind").and_then(Value::as_str).map(str::to_owned);
            Some(LspFoldingRange {
                start_line,
                start_col,
                end_line,
                end_col,
                kind,
            })
        })
        .collect()
}

fn parse_document_symbol_node(item: &Value) -> Option<LspDocumentSymbol> {
    let name = item.get("name").and_then(Value::as_str)?.to_owned();
    let detail = item
        .get("detail")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let kind = item.get("kind").and_then(Value::as_u64).unwrap_or(1) as u32;

    // Hierarchical `DocumentSymbol` carries `range` and `selectionRange`; flat `SymbolInformation`
    // carries `location.range`.
    let range_val = item
        .get("range")
        .or_else(|| item.get("location").and_then(|loc| loc.get("range")))?;
    let (start_line, start_col, end_line, end_col) = parse_range(range_val)?;
    let (selection_start_line, selection_start_col) = item
        .get("selectionRange")
        .and_then(parse_range)
        .map_or((start_line, start_col), |(sl, sc, _, _)| (sl, sc));
    let children = item
        .get("children")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_document_symbol_node).collect())
        .unwrap_or_default();

    Some(LspDocumentSymbol {
        name,
        detail,
        kind,
        start_line,
        start_col,
        end_line,
        end_col,
        selection_start_line,
        selection_start_col,
        children,
    })
}

fn parse_document_symbols(val: &Value) -> Vec<LspDocumentSymbol> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter().filter_map(parse_document_symbol_node).collect()
}

fn parse_signature_help(val: &Value) -> Option<LspSignatureHelp> {
    if val.is_null() {
        return None;
    }
    let sigs_arr = val.get("signatures").and_then(Value::as_array)?;
    let signatures: Vec<LspSignatureInformation> = sigs_arr
        .iter()
        .filter_map(|sig| {
            let label = sig.get("label").and_then(Value::as_str)?.to_owned();
            let documentation = sig.get("documentation").and_then(extract_markup_or_string);
            let parameters = sig
                .get("parameters")
                .and_then(Value::as_array)
                .map(|params| {
                    params
                        .iter()
                        .filter_map(|p| {
                            let param_label = match p.get("label")? {
                                Value::String(s) => s.clone(),
                                Value::Array(bounds) if bounds.len() == 2 => {
                                    let s = bounds[0].as_u64()? as usize;
                                    let e = bounds[1].as_u64()? as usize;
                                    slice_utf16_range(&label, s, e)
                                }
                                _ => return None,
                            };
                            let doc = p.get("documentation").and_then(extract_markup_or_string);
                            Some(LspSignatureParameter {
                                label: param_label,
                                documentation: doc,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let active_parameter = sig
                .get("activeParameter")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            Some(LspSignatureInformation {
                label,
                documentation,
                parameters,
                active_parameter,
            })
        })
        .collect();
    if signatures.is_empty() {
        return None;
    }
    let active_signature = val
        .get("activeSignature")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let active_parameter = val
        .get("activeParameter")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    Some(LspSignatureHelp {
        signatures,
        active_signature,
        active_parameter,
    })
}

fn slice_utf16_range(text: &str, start_u16: usize, end_u16: usize) -> String {
    let mut acc = 0usize;
    let mut start_byte = text.len();
    let mut end_byte = text.len();
    for (byte_idx, ch) in text.char_indices() {
        if acc >= start_u16 && start_byte == text.len() {
            start_byte = byte_idx;
        }
        if acc >= end_u16 {
            end_byte = byte_idx;
            break;
        }
        acc += ch.len_utf16();
    }
    if start_byte <= end_byte && end_byte <= text.len() {
        text[start_byte..end_byte].to_owned()
    } else {
        String::new()
    }
}

fn parse_workspace_labels(val: &Value) -> Vec<LspWorkspaceLabel> {
    let items = if let Some(arr) = val.as_array() {
        arr.as_slice()
    } else if let Some(arr) = val.get("labels").and_then(Value::as_array) {
        arr.as_slice()
    } else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            if let Some(s) = item.as_str() {
                return Some(LspWorkspaceLabel {
                    name: s.to_owned(),
                    uri: None,
                    line: None,
                    col: None,
                    kind: None,
                });
            }
            let name = item
                .get("name")
                .or_else(|| item.get("label"))
                .and_then(Value::as_str)?
                .to_owned();
            let uri = item
                .get("uri")
                .or_else(|| item.get("path"))
                .or_else(|| item.get("location").and_then(|l| l.get("uri")))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let pos = item
                .get("range")
                .and_then(|r| r.get("start"))
                .or_else(|| item.get("position"))
                .or_else(|| {
                    item.get("location")
                        .and_then(|l| l.get("range"))
                        .and_then(|r| r.get("start"))
                });
            let line = pos
                .and_then(|p| p.get("line"))
                .or_else(|| item.get("line"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let col = pos
                .and_then(|p| p.get("character"))
                .or_else(|| item.get("character"))
                .or_else(|| item.get("col"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let kind = item
                .get("kind")
                .or_else(|| item.get("detail"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(LspWorkspaceLabel {
                name,
                uri,
                line,
                col,
                kind,
            })
        })
        .collect()
}

fn parse_document_trace(val: &Value) -> Option<String> {
    if val.is_null() {
        return None;
    }
    if let Some(s) = val.as_str() {
        return Some(s.to_owned());
    }
    if let Some(s) = val.get("trace").and_then(Value::as_str) {
        return Some(s.to_owned());
    }
    serde_json::to_string_pretty(val).ok()
}

fn parse_compile_status(val: &Value) -> Option<LspCompileStatus> {
    let status = val.get("status").and_then(Value::as_str)?.to_owned();
    let path = val.get("path").and_then(Value::as_str).map(str::to_owned);
    let page_count = val
        .get("pageCount")
        .or_else(|| val.get("page_count"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let words_obj = val.get("wordsCount").or_else(|| val.get("words_count"));
    let words_count = words_obj
        .and_then(|w| w.get("words").or(Some(w)))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let chars_count = words_obj
        .and_then(|w| w.get("chars"))
        .or_else(|| val.get("charsCount"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());

    Some(LspCompileStatus {
        status,
        path,
        page_count,
        words_count,
        chars_count,
    })
}

fn parse_outline_node(val: &Value) -> Option<LspOutlineItem> {
    let title = val.get("title").and_then(Value::as_str)?.to_owned();
    let span = val.get("span").and_then(Value::as_str).map(str::to_owned);
    let uri = val.get("uri").and_then(Value::as_str).map(str::to_owned);
    let pos = val
        .get("range")
        .and_then(|r| r.get("start"))
        .or_else(|| val.get("position"));
    let line = pos
        .and_then(|p| p.get("line"))
        .or_else(|| val.get("line"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let col = pos
        .and_then(|p| p.get("character"))
        .or_else(|| val.get("character"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let children = val
        .get("children")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_outline_node).collect())
        .unwrap_or_default();

    Some(LspOutlineItem {
        title,
        span,
        uri,
        line,
        col,
        children,
    })
}

fn parse_document_outline(val: &Value) -> Vec<LspOutlineItem> {
    let items = if let Some(arr) = val.as_array() {
        arr.as_slice()
    } else if let Some(arr) = val.get("items").and_then(Value::as_array) {
        arr.as_slice()
    } else {
        return Vec::new();
    };
    items.iter().filter_map(parse_outline_node).collect()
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
    fn clear_cache_uses_tinymist_do_clear_cache_command() {
        assert_eq!(TINYMIST_CLEAR_CACHE_COMMAND, "tinymist.doClearCache");
    }

    #[test]
    fn initialize_capabilities_and_periscope_options_are_complete() {
        let cfg = TinymistConfig::default();
        let init_opts = build_lsp_initialization_options(&cfg);
        assert_eq!(init_opts["hoverPeriscope"], "enable");

        let params = build_initialize_params("file:///workspace", "workspace", init_opts);
        let td = &params["capabilities"]["textDocument"];
        assert_eq!(td["completion"]["completionItem"]["snippetSupport"], true);
        assert_eq!(
            td["completion"]["completionItem"]["insertReplaceSupport"],
            true
        );
        assert_eq!(
            td["hover"]["contentFormat"],
            json!(["markdown", "plaintext"])
        );
        assert!(
            td["codeAction"]["codeActionLiteralSupport"]["codeActionKind"]["valueSet"].is_array()
        );
        assert!(td["semanticTokens"]["tokenTypes"].is_array());
        assert!(td["inlayHint"].is_object());
        assert!(td["foldingRange"].is_object());
        assert_eq!(
            td["documentSymbol"]["hierarchicalDocumentSymbolSupport"],
            true
        );
        assert_eq!(td["rename"]["prepareSupport"], true);
        assert_eq!(params["initializationOptions"]["hoverPeriscope"], "enable");
    }

    #[test]
    fn parses_completion_snippets_and_additional_edits() {
        let payload = json!({
            "items": [
                {
                    "label": "figure",
                    "kind": 3,
                    "detail": "function",
                    "insertText": "figure($1, caption: [$2])$0",
                    "insertTextFormat": 2,
                    "additionalTextEdits": [{
                        "range": {
                            "start": { "line": 0, "character": 0 },
                            "end": { "line": 0, "character": 0 }
                        },
                        "newText": "#import \"@preview/subpar:0.2.0\"\n"
                    }]
                },
                {
                    "label": "alpha",
                    "kind": 21,
                    "insertTextFormat": 1
                }
            ]
        });

        let items = parse_completion_response(&payload);
        assert_eq!(items.len(), 2);
        assert!(items[0].is_snippet);
        assert_eq!(items[0].additional_text_edits.len(), 1);
        assert_eq!(
            items[0].additional_text_edits[0].new_text,
            "#import \"@preview/subpar:0.2.0\"\n"
        );
        assert!(!items[1].is_snippet);
        assert!(items[1].additional_text_edits.is_empty());
    }

    #[test]
    fn extracts_periscope_svg_and_cleans_hover_contents() {
        let svg_uri = "data:image/svg+xml;base64,PHN2ZyB3aWR0aD0iMTAwIj48L3N2Zz4=";
        let raw_md =
            format!("![Periscope Mode]({svg_uri})\n\n```typ\nlet x = 42\n```\n\nNumeric constant.");
        let payload = json!({
            "contents": { "kind": "markdown", "value": raw_md },
            "range": {
                "start": { "line": 3, "character": 4 },
                "end": { "line": 3, "character": 5 }
            }
        });

        let hover = parse_hover_response(&payload).unwrap();
        assert_eq!(hover.periscope_svg_uri.as_deref(), Some(svg_uri));
        assert_eq!(hover.markdown, raw_md);
        assert!(!hover.contents.contains("data:image/svg+xml"));
        assert!(hover.contents.contains("Numeric constant."));
        assert_eq!(hover.range_start_line, Some(3));
        assert_eq!(hover.range_end_line, Some(3));

        // Periscope-only hover without extra prose must still be returned.
        let image_only = json!({
            "contents": format!("![Periscope Mode]({svg_uri})")
        });
        let hover_only = parse_hover_response(&image_only).unwrap();
        assert_eq!(hover_only.periscope_svg_uri.as_deref(), Some(svg_uri));
        assert!(hover_only.contents.is_empty());
    }

    #[test]
    fn decodes_delta_encoded_semantic_tokens() {
        let payload = json!({
            "data": [
                2, 5, 3, 1, 0, // line 2, col 5, len 3
                0, 4, 6, 5, 2, // line 2, col 9, len 6
                3, 2, 4, 2, 1  // line 5, col 2, len 4
            ]
        });

        let tokens = parse_semantic_tokens(&payload);
        assert_eq!(
            tokens,
            vec![
                LspSemanticToken {
                    line: 2,
                    start_col: 5,
                    length: 3,
                    token_type: 1,
                    modifiers: 0,
                },
                LspSemanticToken {
                    line: 2,
                    start_col: 9,
                    length: 6,
                    token_type: 5,
                    modifiers: 2,
                },
                LspSemanticToken {
                    line: 5,
                    start_col: 2,
                    length: 4,
                    token_type: 2,
                    modifiers: 1,
                },
            ]
        );
    }

    #[test]
    fn parses_navigation_refactor_hints_colors_links_folding_symbols_signatures_and_labels() {
        let def_payload = json!([{
            "targetUri": "file:///a.typ",
            "targetRange": { "start": { "line": 1, "character": 0 }, "end": { "line": 3, "character": 0 } },
            "targetSelectionRange": { "start": { "line": 1, "character": 5 }, "end": { "line": 1, "character": 10 } }
        }]);
        let locs = parse_locations(&def_payload);
        assert_eq!(locs.len(), 1);
        assert_eq!(locs[0].uri, "file:///a.typ");
        assert_eq!(locs[0].start_line, 1);
        assert_eq!(locs[0].start_col, 5);

        let rename_payload = json!({
            "changes": {
                "file:///b.typ": [{
                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                    "newText": "bar"
                }]
            },
            "documentChanges": [{
                "textDocument": { "uri": "file:///a.typ", "version": 1 },
                "edits": [{
                    "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 7 } },
                    "newText": "bar"
                }]
            }]
        });
        let rename_edits = parse_workspace_edit(&rename_payload);
        assert_eq!(rename_edits.len(), 2);
        assert_eq!(rename_edits[0].0, "file:///a.typ");
        assert_eq!(rename_edits[1].0, "file:///b.typ");

        let actions = parse_code_actions(&json!([{
            "title": "Wrap in equation",
            "kind": "refactor.rewrite",
            "isPreferred": true,
            "edit": rename_payload,
            "command": { "command": "tinymist.doClearCache", "arguments": [] }
        }]));
        assert_eq!(actions.len(), 1);
        assert!(actions[0].is_preferred);
        assert_eq!(actions[0].edits.len(), 2);
        assert_eq!(actions[0].command.as_deref(), Some("tinymist.doClearCache"));

        let hints = parse_inlay_hints(&json!([
            {
                "position": { "line": 4, "character": 8 },
                "label": [{ "value": "size" }, { "value": ":" }],
                "kind": 2,
                "paddingRight": true
            }
        ]));
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].label, "size:");
        assert!(hints[0].padding_right);

        let colors = parse_document_colors(&json!([{
            "range": { "start": { "line": 0, "character": 10 }, "end": { "line": 0, "character": 19 } },
            "color": { "red": 1.0, "green": 0.5, "blue": 0.0, "alpha": 1.0 }
        }]));
        assert_eq!(colors.len(), 1);
        assert!((colors[0].green - 0.5).abs() < 1e-6);

        let links = parse_document_links(&json!([{
            "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 12 } },
            "target": "https://typst.app",
            "tooltip": "Open Typst"
        }]));
        assert_eq!(links[0].target.as_deref(), Some("https://typst.app"));

        let folds = parse_folding_ranges(&json!([{
            "startLine": 10,
            "endLine": 25,
            "kind": "region"
        }]));
        assert_eq!(folds[0].start_line, 10);
        assert_eq!(folds[0].end_line, 25);

        let symbols = parse_document_symbols(&json!([{
            "name": "Chapter 1",
            "kind": 15,
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 20, "character": 0 } },
            "selectionRange": { "start": { "line": 0, "character": 2 }, "end": { "line": 0, "character": 11 } },
            "children": [{
                "name": "Section 1.1",
                "kind": 15,
                "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 10, "character": 0 } },
                "selectionRange": { "start": { "line": 2, "character": 3 }, "end": { "line": 2, "character": 14 } }
            }]
        }]));
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].children.len(), 1);
        assert_eq!(symbols[0].children[0].name, "Section 1.1");

        let sig = parse_signature_help(&json!({
            "signatures": [{
                "label": "text(size: length, fill: color)",
                "parameters": [
                    { "label": [5, 17] },
                    { "label": "fill: color" }
                ]
            }],
            "activeSignature": 0,
            "activeParameter": 1
        }))
        .unwrap();
        assert_eq!(sig.active_parameter, 1);
        assert_eq!(sig.signatures[0].parameters[0].label, "size: length");
        assert_eq!(sig.signatures[0].parameters[1].label, "fill: color");

        let labels = parse_workspace_labels(&json!([
            {
                "name": "sec:intro",
                "uri": "file:///main.typ",
                "range": { "start": { "line": 5, "character": 2 }, "end": { "line": 5, "character": 11 } },
                "kind": "heading"
            }
        ]));
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].name, "sec:intro");
        assert_eq!(labels[0].line, Some(5));

        assert_eq!(
            parse_document_trace(&json!({ "trace": "ok-trace" })).as_deref(),
            Some("ok-trace")
        );
    }

    #[test]
    fn dispatches_tinymist_compile_status_and_document_outline_notifications() {
        let stdin: Arc<Mutex<Option<ChildStdin>>> = Arc::new(Mutex::new(None));
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: DiagnosticsMap = Arc::new(Mutex::new(HashMap::new()));
        let rev = Arc::new(AtomicU64::new(0));
        let compile_status: CompileStatusSlot = Arc::new(Mutex::new(None));
        let outline: OutlineSlot = Arc::new(Mutex::new(Vec::new()));
        let cfg_opts: SharedConfigOptions = Arc::new(Mutex::new(json!({})));

        dispatch_incoming_message(
            json!({
                "jsonrpc": "2.0",
                "method": "tinymist/compileStatus",
                "params": {
                    "status": "compileSuccess",
                    "path": "main.typ",
                    "pageCount": 12,
                    "wordsCount": { "words": 1540, "chars": 9800 }
                }
            }),
            &stdin,
            &pending,
            &diagnostics,
            &rev,
            &compile_status,
            &outline,
            &cfg_opts,
        );
        let status = compile_status.lock().unwrap().clone().unwrap();
        assert_eq!(status.status, "compileSuccess");
        assert_eq!(status.page_count, Some(12));
        assert_eq!(status.words_count, Some(1540));
        assert_eq!(status.chars_count, Some(9800));

        dispatch_incoming_message(
            json!({
                "jsonrpc": "2.0",
                "method": "tinymist/documentOutline",
                "params": {
                    "items": [{
                        "title": "Introduction",
                        "span": "123",
                        "uri": "file:///main.typ",
                        "range": { "start": { "line": 4, "character": 0 }, "end": { "line": 4, "character": 14 } },
                        "children": [{
                            "title": "Motivation",
                            "line": 12
                        }]
                    }]
                }
            }),
            &stdin,
            &pending,
            &diagnostics,
            &rev,
            &compile_status,
            &outline,
            &cfg_opts,
        );
        let items = outline.lock().unwrap().clone();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Introduction");
        assert_eq!(items[0].line, Some(4));
        assert_eq!(items[0].children.len(), 1);
        assert_eq!(items[0].children[0].title, "Motivation");
        assert_eq!(items[0].children[0].line, Some(12));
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
