//! Pure-Rust bidirectional SyncTeX client powered by `tinymist preview`'s native WebSocket
//! Control Plane & Data Plane protocol (the exact engine used by VS Code Tinymist).
//!
//! - **Preview → Editor (`click_preview`)**: sends `src-point {"page_no":N,"x":X,"y":Y}` over the
//!   Data Plane WebSocket and receives `{"event":"editorScrollTo","filepath":...,"start":[line,col],"end":[line,col]}`
//!   on the Control Plane WebSocket — resolving clicks to the exact 0-based `(line, col)` in the
//!   Typst source buffer via `typst_ide::jump_from_click`.
//! - **Editor → Preview (`sync_cursor_to_preview`)**: sends
//!   `{"event":"panelScrollTo","filepath":...,"line":L,"character":C}` over the Control Plane
//!   WebSocket and receives `jump,<page_no> <x_pt> <y_pt>` on the Data Plane WebSocket.
//! - **Live Unsaved Buffer Sync (`update_memory_file`)**: pushes live in-memory buffer contents via
//!   `{"event":"updateMemoryFiles","files":{...}}` so SyncTeX stays accurate on every keystroke
//!   even before the user saves to disk.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::Engine as _;
use ecclesia_net::{NetGate, NetworkMode};
use serde_json::{Value, json};

use crate::backend::{BackendError, apply_offline_env, configure_background_command};

/// Exact source location returned by `tinymist preview` (`editorScrollTo`) when the user clicks
/// on a rendered Typst preview page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorJumpTarget {
    /// Source file path resolved by Tinymist.
    pub filepath: PathBuf,
    /// 0-based start line in `filepath`.
    pub start_line: usize,
    /// 0-based start character column in `filepath`.
    pub start_col: usize,
    /// 0-based end line in `filepath`.
    pub end_line: usize,
    /// 0-based end character column in `filepath`.
    pub end_col: usize,
    /// Monotonic event sequence number.
    pub seq: u64,
}

/// Exact page coordinate returned by `tinymist preview` (`jump,<page> <x> <y>`) when the editor
/// cursor moves (`panelScrollTo`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewJumpTarget {
    /// 0-based page index.
    pub page_index: usize,
    /// X coordinate in Typst points from left edge of page.
    pub x_pt: f32,
    /// Y coordinate in Typst points from top edge of page.
    pub y_pt: f32,
    /// Monotonic event sequence number.
    pub seq: u64,
}

#[derive(Debug, Default)]
struct SyncMailbox {
    editor_jump: Option<EditorJumpTarget>,
    preview_jump: Option<PreviewJumpTarget>,
}

/// Managed `tinymist preview` child process with pure-Rust RFC 6455 Control & Data Plane
/// WebSocket connections for exact bidirectional Preview ↔ Editor SyncTeX.
pub struct TinymistSyncSession {
    source_path: PathBuf,
    temp_input: Option<PathBuf>,
    child: Mutex<Option<Child>>,
    ctrl_writer: Arc<Mutex<Option<TcpStream>>>,
    data_writer: Arc<Mutex<Option<TcpStream>>>,
    mailbox: Arc<Mutex<SyncMailbox>>,
    notify: Arc<Condvar>,
    jump_seq: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl std::fmt::Debug for TinymistSyncSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TinymistSyncSession")
            .field("source_path", &self.source_path)
            .field("alive", &self.alive.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

impl TinymistSyncSession {
    /// Starts a background `tinymist preview --no-open` server on ephemeral loopback ports and
    /// attaches both Control Plane and Data Plane WebSocket clients.
    ///
    /// If `source_file` does not exist on disk yet (e.g. an unsaved/sample Typst buffer), writes a
    /// temporary `.typ` mirror inside `working_dir/.ecclesia/` (or system temp) and keeps it in
    /// sync via `updateMemoryFiles`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::ProcessSpawn`] if `tinymist_binary` cannot be launched or if the
    /// local loopback WebSocket handshake fails within the startup timeout.
    pub fn start(
        tinymist_binary: &Path,
        source_file: Option<&Path>,
        working_dir: Option<&Path>,
        initial_source: &str,
        net_gate: &NetGate,
    ) -> Result<Self, BackendError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let binary_label = tinymist_binary.to_string_lossy().into_owned();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);

        let (source_path, temp_input) = match source_file.filter(|p| p.is_file()) {
            Some(existing) => (existing.to_path_buf(), None),
            None => {
                let tmp = std::env::temp_dir().join(format!(
                    "ecclesia_tinymist_sync_{}_{seq}.typ",
                    std::process::id()
                ));
                std::fs::write(&tmp, initial_source.as_bytes()).map_err(|source| {
                    BackendError::ProcessSpawn {
                        binary: binary_label.clone(),
                        source,
                    }
                })?;
                (tmp.clone(), Some(tmp))
            }
        };

        let mut cmd = Command::new(tinymist_binary);
        cmd.arg("preview")
            .arg("--no-open")
            .arg("--control-plane-host")
            .arg("127.0.0.1:0")
            .arg("--data-plane-host")
            .arg("127.0.0.1:0")
            .arg(&source_path);

        if let Some(root) = working_dir.filter(|d| d.is_dir()) {
            cmd.arg("--root")
                .arg(root)
                .arg("--font-path")
                .arg(root)
                .current_dir(root);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        configure_background_command(&mut cmd);

        if net_gate.mode() == NetworkMode::Offline {
            apply_offline_env(&mut cmd);
        }

        let mut child = cmd.spawn().map_err(|source| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source,
        })?;

        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(tmp) = &temp_input {
                let _ = std::fs::remove_file(tmp);
            }
            return Err(BackendError::ProcessSpawn {
                binary: binary_label,
                source: std::io::Error::other("failed to capture tinymist preview stderr"),
            });
        };

        // Read stderr on a background thread until both ephemeral ports are announced, then keep
        // draining stderr so the OS pipe buffer never blocks Tinymist.
        let ports_pair = Arc::new((
            Mutex::new((None::<SocketAddr>, None::<SocketAddr>)),
            Condvar::new(),
        ));
        let ports_clone = Arc::clone(&ports_pair);
        let stderr_thread = thread::Builder::new()
            .name(format!("tinymist-sync-stderr-{seq}"))
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line) {
                    if n == 0 {
                        break;
                    }
                    let (lock, cvar) = &*ports_clone;
                    if let Some(addr) =
                        parse_listening_addr(&line, "Control panel server listening on:")
                        && let Ok(mut guard) = lock.lock()
                    {
                        guard.0 = Some(addr);
                        cvar.notify_all();
                    } else if let Some(addr) =
                        parse_listening_addr(&line, "Data plane server listening on:")
                        && let Ok(mut guard) = lock.lock()
                    {
                        guard.1 = Some(addr);
                        cvar.notify_all();
                    }
                    line.clear();
                }
            })
            .ok();

        let deadline = Instant::now() + Duration::from_secs(4);
        let (ctrl_addr, data_addr) = {
            let (lock, cvar) = &*ports_pair;
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                if let (Some(c), Some(d)) = (guard.0, guard.1) {
                    break (c, d);
                }
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(tmp) = &temp_input {
                        let _ = std::fs::remove_file(tmp);
                    }
                    return Err(BackendError::ProcessSpawn {
                        binary: binary_label,
                        source: std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "timed out waiting for tinymist preview server ports",
                        ),
                    });
                }
                let (next_guard, _) = cvar
                    .wait_timeout(guard, rem)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard = next_guard;
            }
        };

        let ctrl_stream = match ws_connect(ctrl_addr, Duration::from_secs(3)) {
            Ok(s) => s,
            Err(source) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(tmp) = &temp_input {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(BackendError::ProcessSpawn {
                    binary: binary_label,
                    source,
                });
            }
        };
        let data_stream = match ws_connect(data_addr, Duration::from_secs(3)) {
            Ok(s) => s,
            Err(source) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(tmp) = &temp_input {
                    let _ = std::fs::remove_file(tmp);
                }
                return Err(BackendError::ProcessSpawn {
                    binary: binary_label,
                    source,
                });
            }
        };

        let ctrl_reader_sock =
            ctrl_stream
                .try_clone()
                .map_err(|source| BackendError::ProcessSpawn {
                    binary: binary_label.clone(),
                    source,
                })?;
        let data_reader_sock =
            data_stream
                .try_clone()
                .map_err(|source| BackendError::ProcessSpawn {
                    binary: binary_label,
                    source,
                })?;

        let ctrl_writer = Arc::new(Mutex::new(Some(ctrl_stream)));
        let data_writer = Arc::new(Mutex::new(Some(data_stream)));
        let mailbox = Arc::new(Mutex::new(SyncMailbox::default()));
        let notify = Arc::new(Condvar::new());
        let jump_seq = Arc::new(AtomicU64::new(0));
        let alive = Arc::new(AtomicBool::new(true));

        let mut threads = Vec::with_capacity(3);
        if let Some(h) = stderr_thread {
            threads.push(h);
        }

        // Control Plane reader thread: parses `editorScrollTo` JSON events.
        {
            let alive_c = Arc::clone(&alive);
            let mb = Arc::clone(&mailbox);
            let cvar = Arc::clone(&notify);
            let seq_atom = Arc::clone(&jump_seq);
            let writer_c = Arc::clone(&ctrl_writer);
            if let Ok(h) = thread::Builder::new()
                .name(format!("tinymist-sync-ctrl-{seq}"))
                .spawn(move || {
                    run_ctrl_reader(ctrl_reader_sock, writer_c, mb, cvar, seq_atom, alive_c);
                })
            {
                threads.push(h);
            }
        }

        // Data Plane reader thread: parses `jump,<page> <x> <y>` events & drains `diff-v1`.
        {
            let alive_d = Arc::clone(&alive);
            let mb = Arc::clone(&mailbox);
            let cvar = Arc::clone(&notify);
            let seq_atom = Arc::clone(&jump_seq);
            let writer_d = Arc::clone(&data_writer);
            if let Ok(h) = thread::Builder::new()
                .name(format!("tinymist-sync-data-{seq}"))
                .spawn(move || {
                    run_data_reader(data_reader_sock, writer_d, mb, cvar, seq_atom, alive_d);
                })
            {
                threads.push(h);
            }
        }

        let session = Self {
            source_path,
            temp_input,
            child: Mutex::new(Some(child)),
            ctrl_writer,
            data_writer,
            mailbox,
            notify,
            jump_seq,
            alive,
            threads: Mutex::new(threads),
        };

        // Prime Tinymist data plane & push current in-memory text so clicks resolve immediately
        // even for unsaved edits.
        session.send_data_text("current");
        session.update_memory_file(initial_source);

        Ok(session)
    }

    /// Returns the filesystem path Tinymist is tracking for this session.
    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }

    /// Returns `true` while the background `tinymist preview` WebSocket session is active.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Pushes live unsaved editor text into Tinymist's in-memory filesystem overlay so SyncTeX
    /// line/column resolution matches the exact live buffer before saving to disk.
    pub fn update_memory_file(&self, source: &str) {
        if !self.is_connected() {
            return;
        }
        let key = self.source_path.to_string_lossy().into_owned();
        let mut files = serde_json::Map::new();
        files.insert(key, Value::String(source.to_owned()));
        let msg = json!({
            "event": "updateMemoryFiles",
            "files": files,
        });
        if let Ok(text) = serde_json::to_string(&msg) {
            self.send_ctrl_text(&text);
        }
    }

    /// Sends a preview click at `(page_index, x_pt, y_pt)` (0-based page, coordinates in Typst
    /// points from top-left of the page) to Tinymist (`src-point`), triggering an exact
    /// `editorScrollTo` response on the Control Plane.
    pub fn click_preview(&self, page_index: usize, x_pt: f32, y_pt: f32) {
        if !self.is_connected() {
            return;
        }
        let payload = format!(
            "src-point {{\"page_no\":{},\"x\":{:.3},\"y\":{:.3}}}",
            page_index + 1,
            x_pt.max(0.0),
            y_pt.max(0.0)
        );
        self.send_data_text(&payload);
    }

    /// Sends an editor cursor position (`line`, `col`, both 0-based) to Tinymist (`panelScrollTo`),
    /// triggering a `jump,<page> <x> <y>` response on the Data Plane.
    pub fn sync_cursor_to_preview(&self, line: usize, col: usize) {
        if !self.is_connected() {
            return;
        }
        let msg = json!({
            "event": "panelScrollTo",
            "filepath": self.source_path.to_string_lossy(),
            "line": line,
            "character": col,
        });
        if let Ok(text) = serde_json::to_string(&msg) {
            self.send_ctrl_text(&text);
        }
    }

    /// Takes the most recent Preview → Editor jump target (`editorScrollTo`), if any.
    #[must_use]
    pub fn take_editor_jump(&self) -> Option<EditorJumpTarget> {
        self.mailbox
            .lock()
            .ok()
            .and_then(|mut guard| guard.editor_jump.take())
    }

    /// Blocks up to `timeout` waiting for the next Preview → Editor jump target (`editorScrollTo`).
    #[must_use]
    pub fn wait_editor_jump(&self, timeout: Duration) -> Option<EditorJumpTarget> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.mailbox.lock().ok()?;
        loop {
            if let Some(target) = guard.editor_jump.take() {
                return Some(target);
            }
            if !self.alive.load(Ordering::Acquire) {
                return None;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            let (next, res) = self.notify.wait_timeout(guard, rem).ok()?;
            guard = next;
            if res.timed_out() {
                return guard.editor_jump.take();
            }
        }
    }

    /// Takes the most recent Editor → Preview jump target (`jump,<page> <x> <y>`), if any.
    #[must_use]
    pub fn take_preview_jump(&self) -> Option<PreviewJumpTarget> {
        self.mailbox
            .lock()
            .ok()
            .and_then(|mut guard| guard.preview_jump.take())
    }

    /// Blocks up to `timeout` waiting for the next Editor → Preview jump target.
    #[must_use]
    pub fn wait_preview_jump(&self, timeout: Duration) -> Option<PreviewJumpTarget> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.mailbox.lock().ok()?;
        loop {
            if let Some(target) = guard.preview_jump.take() {
                return Some(target);
            }
            if !self.alive.load(Ordering::Acquire) {
                return None;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            let (next, res) = self.notify.wait_timeout(guard, rem).ok()?;
            guard = next;
            if res.timed_out() {
                return guard.preview_jump.take();
            }
        }
    }

    /// Returns the monotonic jump event sequence counter for cheap reactive polling.
    #[must_use]
    pub fn jump_seq(&self) -> u64 {
        self.jump_seq.load(Ordering::Acquire)
    }

    /// Gracefully closes both WebSockets and terminates the background `tinymist preview` process.
    pub fn stop(&self) {
        self.alive.store(false, Ordering::Release);
        self.notify.notify_all();
        if let Ok(mut g) = self.ctrl_writer.lock()
            && let Some(sock) = g.take()
        {
            let _ = sock.shutdown(std::net::Shutdown::Both);
        }
        if let Ok(mut g) = self.data_writer.lock()
            && let Some(sock) = g.take()
        {
            let _ = sock.shutdown(std::net::Shutdown::Both);
        }
        if let Ok(mut g) = self.child.lock()
            && let Some(mut child) = g.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn send_ctrl_text(&self, text: &str) {
        if let Ok(mut g) = self.ctrl_writer.lock()
            && let Some(sock) = g.as_mut()
            && ws_send_frame(sock, 0x1, text.as_bytes()).is_err()
        {
            self.alive.store(false, Ordering::Release);
        }
    }

    fn send_data_text(&self, text: &str) {
        if let Ok(mut g) = self.data_writer.lock()
            && let Some(sock) = g.as_mut()
            && ws_send_frame(sock, 0x1, text.as_bytes()).is_err()
        {
            self.alive.store(false, Ordering::Release);
        }
    }
}

impl Drop for TinymistSyncSession {
    fn drop(&mut self) {
        self.stop();
        if let Ok(mut g) = self.threads.lock() {
            for handle in g.drain(..) {
                let _ = handle.join();
            }
        }
        if let Some(tmp) = &self.temp_input {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

fn parse_listening_addr(line: &str, marker: &str) -> Option<SocketAddr> {
    let idx = line.find(marker)?;
    let tail = line[idx + marker.len()..].trim();
    let token = tail.split_whitespace().next()?;
    token.parse::<SocketAddr>().ok()
}

fn run_ctrl_reader(
    mut sock: TcpStream,
    writer: Arc<Mutex<Option<TcpStream>>>,
    mailbox: Arc<Mutex<SyncMailbox>>,
    notify: Arc<Condvar>,
    jump_seq: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
) {
    let _ = sock.set_read_timeout(None);
    while alive.load(Ordering::Acquire) {
        match ws_recv_frame(&mut sock) {
            Ok((0x1, payload)) => {
                if let Ok(text) = std::str::from_utf8(&payload)
                    && let Some(target) = parse_editor_scroll_to(text, &jump_seq)
                    && let Ok(mut mb) = mailbox.lock()
                {
                    mb.editor_jump = Some(target);
                    notify.notify_all();
                }
            }
            Ok((0x9, payload)) => {
                // Reply to WebSocket Ping with Pong.
                if let Ok(mut g) = writer.lock()
                    && let Some(w) = g.as_mut()
                {
                    let _ = ws_send_frame(w, 0xA, &payload);
                }
            }
            Ok((0x8, _)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    alive.store(false, Ordering::Release);
    notify.notify_all();
}

fn run_data_reader(
    mut sock: TcpStream,
    writer: Arc<Mutex<Option<TcpStream>>>,
    mailbox: Arc<Mutex<SyncMailbox>>,
    notify: Arc<Condvar>,
    jump_seq: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
) {
    let _ = sock.set_read_timeout(None);
    while alive.load(Ordering::Acquire) {
        match ws_recv_frame(&mut sock) {
            Ok((0x1 | 0x2, payload)) => {
                if let Some(target) = parse_data_jump_frame(&payload, &jump_seq)
                    && let Ok(mut mb) = mailbox.lock()
                {
                    mb.preview_jump = Some(target);
                    notify.notify_all();
                }
            }
            Ok((0x9, payload)) => {
                if let Ok(mut g) = writer.lock()
                    && let Some(w) = g.as_mut()
                {
                    let _ = ws_send_frame(w, 0xA, &payload);
                }
            }
            Ok((0x8, _)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    alive.store(false, Ordering::Release);
    notify.notify_all();
}

/// Parses a Tinymist Control Plane `editorScrollTo` JSON message.
pub(crate) fn parse_editor_scroll_to(text: &str, jump_seq: &AtomicU64) -> Option<EditorJumpTarget> {
    let val: Value = serde_json::from_str(text).ok()?;
    if val.get("event").and_then(Value::as_str) != Some("editorScrollTo") {
        return None;
    }
    let filepath = PathBuf::from(val.get("filepath").and_then(Value::as_str)?);
    let start = val.get("start").and_then(Value::as_array)?;
    let start_line = usize::try_from(start.first()?.as_u64()?).ok()?;
    let start_col = usize::try_from(start.get(1)?.as_u64()?).ok()?;
    let (end_line, end_col) = val
        .get("end")
        .and_then(Value::as_array)
        .and_then(|end| {
            let el = usize::try_from(end.first()?.as_u64()?).ok()?;
            let ec = usize::try_from(end.get(1)?.as_u64()?).ok()?;
            Some((el, ec))
        })
        .unwrap_or((start_line, start_col));
    let seq = jump_seq.fetch_add(1, Ordering::AcqRel).saturating_add(1);
    Some(EditorJumpTarget {
        filepath,
        start_line,
        start_col,
        end_line,
        end_col,
        seq,
    })
}

/// Parses a Tinymist Data Plane `jump,<page_no> <x_pt> <y_pt>` frame.
pub(crate) fn parse_data_jump_frame(
    payload: &[u8],
    jump_seq: &AtomicU64,
) -> Option<PreviewJumpTarget> {
    if !payload.starts_with(b"jump,") {
        return None;
    }
    let text = std::str::from_utf8(&payload[5..]).ok()?.trim();
    let mut parts = text.split_whitespace();
    let page_no: usize = parts.next()?.parse().ok()?;
    let x_pt: f32 = parts.next()?.parse().ok()?;
    let y_pt: f32 = parts.next()?.parse().ok()?;
    let seq = jump_seq.fetch_add(1, Ordering::AcqRel).saturating_add(1);
    Some(PreviewJumpTarget {
        page_index: page_no.saturating_sub(1),
        x_pt,
        y_pt,
        seq,
    })
}

// ---------------------------------------------------------------------------
// Minimal RFC 6455 loopback WebSocket client (pure safe Rust, zero extra crates)
// ---------------------------------------------------------------------------

fn ws_connect(addr: SocketAddr, timeout: Duration) -> std::io::Result<TcpStream> {
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let nonce = make_ws_nonce();
    let key = base64::engine::general_purpose::STANDARD.encode(nonce);
    let req = format!(
        "GET / HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    let mut response = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !response.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte)?;
        response.push(byte[0]);
        if response.len() > 8192 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "WebSocket handshake header too large",
            ));
        }
    }
    let header_str = std::str::from_utf8(&response).unwrap_or("");
    if !header_str.starts_with("HTTP/1.1 101") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!(
                "WebSocket upgrade rejected: {}",
                header_str.lines().next().unwrap_or("unknown")
            ),
        ));
    }
    Ok(stream)
}

fn ws_send_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mask = make_mask_key();
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65_535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    stream.write_all(&frame)?;
    stream.flush()
}

fn ws_recv_frame(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header)?;
    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let len_code = header[1] & 0x7F;
    let payload_len: usize = match len_code {
        0..=125 => usize::from(len_code),
        126 => {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            usize::from(u16::from_be_bytes(ext))
        }
        _ => {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext)?;
            usize::try_from(u64::from_be_bytes(ext)).unwrap_or(0)
        }
    };
    if payload_len > 64 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "WebSocket frame exceeds 64 MiB limit",
        ));
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        stream.read_exact(&mut m)?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; payload_len];
    stream.read_exact(&mut payload)?;
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok((opcode, payload))
}

fn make_ws_nonce() -> [u8; 16] {
    static NONCE_SEQ: AtomicU64 = AtomicU64::new(1);
    let n = NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0u64, |d| d.as_nanos() as u64);
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&t.to_le_bytes());
    out[8..].copy_from_slice(&n.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes());
    out
}

fn make_mask_key() -> [u8; 4] {
    static MASK_SEQ: AtomicU64 = AtomicU64::new(0x1357_9BDF);
    let v = MASK_SEQ
        .fetch_add(0x2468_ACE1, Ordering::Relaxed)
        .wrapping_mul(0x517C_C1B7_2722_0A95);
    (v as u32).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::detect_tinymist_binary;

    #[test]
    fn parses_control_and_data_plane_sync_messages() {
        let seq = AtomicU64::new(0);
        let editor = parse_editor_scroll_to(
            r#"{"event":"editorScrollTo","filepath":"C:\\docs\\paper.typ","start":[12,4],"end":[12,9]}"#,
            &seq,
        )
        .expect("editorScrollTo");
        assert_eq!(editor.start_line, 12);
        assert_eq!(editor.start_col, 4);
        assert_eq!(editor.end_line, 12);
        assert_eq!(editor.end_col, 9);

        let preview = parse_data_jump_frame(b"jump,3 56.69 122.25", &seq).expect("jump");
        assert_eq!(preview.page_index, 2);
        assert!((preview.x_pt - 56.69).abs() < 0.01);
        assert!((preview.y_pt - 122.25).abs() < 0.01);
    }

    #[test]
    fn live_tinymist_bidirectional_synctex_resolves_exact_line_and_column() {
        let Some(tool) = detect_tinymist_binary(None) else {
            return;
        };
        let src = "#set page(paper: \"a4\", margin: 2cm)\n= Hello World <intro>\nThis is a *Typst* paragraph for exact SyncTeX.\n\n== Second Section\nAnother line for click jump.\n";
        let gate = NetGate::default();
        let session = TinymistSyncSession::start(&tool.path, None, None, src, &gate)
            .expect("start tinymist sync session");

        // Give Tinymist ~250ms to finish its initial ~9ms compile.
        thread::sleep(Duration::from_millis(300));

        // 1. Preview -> Editor: click on line 2 (`This is a *Typst* paragraph...`) at (100pt, 82pt).
        session.click_preview(0, 100.0, 82.0);
        let jump = session
            .wait_editor_jump(Duration::from_secs(3))
            .expect("expected exact editorScrollTo from Tinymist");
        assert_eq!(
            jump.start_line, 2,
            "click on body paragraph must resolve to 0-based line 2"
        );
        assert!(
            jump.start_col >= 5,
            "click at x=100pt must resolve past col 5, got {}",
            jump.start_col
        );

        // 2. Editor -> Preview: sync cursor at line 5 col 3 -> expect jump on page 0 around y~122pt.
        session.sync_cursor_to_preview(5, 3);
        let pjump = session
            .wait_preview_jump(Duration::from_secs(3))
            .expect("expected exact jump from Tinymist panelScrollTo");
        assert_eq!(pjump.page_index, 0);
        assert!(
            pjump.y_pt > 100.0 && pjump.y_pt < 160.0,
            "unexpected y_pt: {}",
            pjump.y_pt
        );
    }
}
