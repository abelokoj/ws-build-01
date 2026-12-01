//! Persistent warm `typst watch` incremental preview session for low-latency live rendering.

use std::fmt;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use ecclesia_net::{NetGate, NetworkMode};

use crate::backend::{
    BackendError, RenderedTypstPage, TypstPreviewResult, apply_offline_env,
    configure_background_command, parse_cli_diagnostics,
};

/// Monotonic session counter used to generate collision-free temporary watch paths.
static WATCH_SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Maximum bytes of stderr diagnostic text buffered for a single compile cycle.
const MAX_ACCUMULATED_STDERR_BYTES: usize = 64 * 1024;

/// Timestamp gap beyond which a trailing `page-*.png` file is treated as a leftover from an
/// earlier longer document.
const STALE_PAGE_GAP: Duration = Duration::from_millis(50);

/// Shared snapshot state updated by the stderr monitor thread and read by the UI thread.
#[derive(Debug, Default)]
struct WatchSharedState {
    latest: Option<(u64, TypstPreviewResult)>,
    last_write_instant: Option<Instant>,
}

/// Tracks whether trailing stderr diagnostic lines belong to the just-reported compile outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PostCompileState {
    None,
    Error { compile_time_ms: u64 },
    Warnings,
}

/// Cleanup guard used during [`TypstWatchSession::start`] before ownership transfers to `Self`.
struct StartupCleanupGuard {
    tmp_dir: Option<PathBuf>,
    watched_input_path: Option<PathBuf>,
    created_ecclesia_dir: Option<PathBuf>,
}

impl StartupCleanupGuard {
    fn disarm(&mut self) {
        self.tmp_dir = None;
        self.watched_input_path = None;
        self.created_ecclesia_dir = None;
    }
}

impl Drop for StartupCleanupGuard {
    fn drop(&mut self) {
        if let Some(input) = self.watched_input_path.take() {
            let _ = std::fs::remove_file(input);
        }
        if let Some(dir) = self.created_ecclesia_dir.take() {
            let _ = std::fs::remove_dir(dir);
        }
        if let Some(tmp) = self.tmp_dir.take() {
            let _ = std::fs::remove_dir_all(tmp);
        }
    }
}

/// Persistent incremental `typst watch` compiler session for instant live PNG preview updates.
///
/// Keeps a warm `typst watch` subprocess alive in the background so incremental edits leverage
/// Typst's in-memory memoization cache instead of paying cold-start font discovery and process
/// spawn latency on every keystroke.
///
/// Dropping the session terminates the child process, joins background worker threads, and removes
/// all temporary input and rendered page files cleanly.
pub struct TypstWatchSession {
    binary_path: PathBuf,
    ppi: u32,
    tx: Mutex<Option<mpsc::Sender<String>>>,
    shared: Arc<Mutex<WatchSharedState>>,
    notify: Arc<Condvar>,
    revision: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    dark_mode: Arc<AtomicBool>,
    child: Mutex<Option<Child>>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
    monitor_thread: Mutex<Option<JoinHandle<()>>>,
    tmp_dir: PathBuf,
    watched_input_path: PathBuf,
    created_ecclesia_dir: Option<PathBuf>,
}

impl fmt::Debug for TypstWatchSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TypstWatchSession")
            .field("binary_path", &self.binary_path)
            .field("ppi", &self.ppi)
            .field("revision", &self.revision())
            .field("alive", &self.alive.load(Ordering::Acquire))
            .field("tmp_dir", &self.tmp_dir)
            .field("watched_input_path", &self.watched_input_path)
            .finish_non_exhaustive()
    }
}

// Compile-time guarantee that TypstWatchSession remains Send + Sync for shared UI/worker storage.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TypstWatchSession>();
};

impl TypstWatchSession {
    /// Starts a persistent `typst watch` incremental preview session.
    ///
    /// Clamps `ppi` to `72..=300`, honors Air-Gapped Offline Mode via [`NetGate`], writes
    /// rendered PNG pages strictly inside a dedicated temporary directory, and places the watched
    /// `.typ` buffer inside `<working_dir>/.ecclesia/` when `working_dir` is writable so relative
    /// `#include`, `#image`, and `#bibliography` paths resolve against the project root.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::ProcessSpawn`] if the temporary session directory or watched input
    /// file cannot be created, if `typst_binary` fails to spawn, or if its stderr pipe cannot be
    /// attached.
    pub fn start(
        typst_binary: &Path,
        working_dir: Option<&Path>,
        initial_source: &str,
        ppi: u32,
        net_gate: &NetGate,
    ) -> Result<Self, BackendError> {
        Self::start_with_dark_mode(
            typst_binary,
            working_dir,
            initial_source,
            ppi,
            net_gate,
            true,
        )
    }

    /// Starts a persistent `typst watch` incremental preview session with explicit control over
    /// eager Smart Dark Mode PNG generation (`dark_mode = false` skips per-edit PNG inversion for
    /// instant light-mode previews).
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::ProcessSpawn`] if the session cannot be initialized or spawned.
    pub fn start_with_dark_mode(
        typst_binary: &Path,
        working_dir: Option<&Path>,
        initial_source: &str,
        ppi: u32,
        net_gate: &NetGate,
        initial_dark_mode: bool,
    ) -> Result<Self, BackendError> {
        let clamped_ppi = ppi.clamp(72, 300);
        let binary_label = typst_binary.to_string_lossy().into_owned();
        let pid = std::process::id();
        let seq = WATCH_SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);

        let tmp_dir = std::env::temp_dir().join(format!("ecclesia_typst_watch_{pid}_{seq}"));
        std::fs::create_dir_all(&tmp_dir).map_err(|source| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source,
        })?;

        let mut startup_guard = StartupCleanupGuard {
            tmp_dir: Some(tmp_dir.clone()),
            watched_input_path: None,
            created_ecclesia_dir: None,
        };

        let active_dir = working_dir.filter(|dir| dir.is_dir());
        let (watched_input_path, root_dir, created_ecclesia_dir) =
            prepare_watched_input(active_dir, &tmp_dir, initial_source, pid, seq).map_err(
                |source| BackendError::ProcessSpawn {
                    binary: binary_label.clone(),
                    source,
                },
            )?;
        startup_guard.watched_input_path = Some(watched_input_path.clone());
        startup_guard.created_ecclesia_dir = created_ecclesia_dir.clone();

        let output_template = tmp_dir.join("page-{p}.png");

        let mut cmd = Command::new(typst_binary);
        cmd.arg("watch")
            .arg(&watched_input_path)
            .arg(&output_template)
            .arg("--format")
            .arg("png")
            .arg("--ppi")
            .arg(clamped_ppi.to_string());

        if let Some(root) = &root_dir {
            cmd.arg("--root").arg(root).current_dir(root);
        }
        if let Some(dir) = active_dir {
            cmd.arg("--font-path").arg(dir);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        configure_background_command(&mut cmd);

        if net_gate.mode() == NetworkMode::Offline {
            apply_offline_env(&mut cmd);
            log::debug!("starting `{binary_label}` watch session in Air-Gapped Offline Mode");
        }

        let mut child = cmd.spawn().map_err(|source| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source,
        })?;

        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BackendError::ProcessSpawn {
                binary: binary_label,
                source: std::io::Error::other("failed to capture stderr for typst watch"),
            });
        };

        let (tx, rx) = mpsc::channel::<String>();
        let shared = Arc::new(Mutex::new(WatchSharedState {
            latest: None,
            last_write_instant: Some(Instant::now()),
        }));
        let notify = Arc::new(Condvar::new());
        let revision = Arc::new(AtomicU64::new(0));
        let alive = Arc::new(AtomicBool::new(true));
        let shutdown = Arc::new(AtomicBool::new(false));
        let dark_mode = Arc::new(AtomicBool::new(initial_dark_mode));

        let writer_handle = {
            let input_path = watched_input_path.clone();
            let shutdown_flag = Arc::clone(&shutdown);
            let shared_state = Arc::clone(&shared);
            let initial = initial_source.to_owned();
            thread::Builder::new()
                .name(format!("ecclesia-typst-watch-writer-{seq}"))
                .spawn(move || {
                    run_writer_loop(rx, &input_path, initial, &shutdown_flag, &shared_state);
                })
                .ok()
        };

        let monitor_handle = {
            let monitor_ctx = StderrMonitorContext {
                tmp_dir: tmp_dir.clone(),
                output_template,
                binary_used: typst_binary.to_path_buf(),
                ppi: clamped_ppi,
                shared: Arc::clone(&shared),
                notify: Arc::clone(&notify),
                revision: Arc::clone(&revision),
                alive: Arc::clone(&alive),
                shutdown: Arc::clone(&shutdown),
            };
            thread::Builder::new()
                .name(format!("ecclesia-typst-watch-monitor-{seq}"))
                .spawn(move || {
                    run_stderr_monitor(stderr, &monitor_ctx);
                })
                .ok()
        };

        // Transfer filesystem cleanup responsibility to `TypstWatchSession::drop`.
        startup_guard.disarm();

        Ok(Self {
            binary_path: typst_binary.to_path_buf(),
            ppi: clamped_ppi,
            tx: Mutex::new(Some(tx)),
            shared,
            notify,
            revision,
            alive,
            shutdown,
            dark_mode,
            child: Mutex::new(Some(child)),
            writer_thread: Mutex::new(writer_handle),
            monitor_thread: Mutex::new(monitor_handle),
            tmp_dir,
            watched_input_path,
            created_ecclesia_dir,
        })
    }

    /// Updates whether rendered pages eagerly compute Smart Dark Mode PNG variants.
    pub fn set_dark_mode(&self, enabled: bool) {
        self.dark_mode.store(enabled, Ordering::Release);
    }

    /// Enqueues an updated Typst source buffer for the background writer thread without blocking.
    ///
    /// Rapid consecutive calls automatically coalesce to the latest buffer before writing to disk.
    pub fn update_source(&self, source: &str) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        if let Ok(guard) = self.tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(source.to_owned());
        }
    }

    /// Returns the monotonic revision counter of the latest published compile result (`0` before
    /// the first compile finishes) in O(1) time.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Returns a cloned snapshot of the latest compiled preview result and its revision, if any.
    #[must_use]
    pub fn latest_result(&self) -> Option<(u64, TypstPreviewResult)> {
        self.shared
            .lock()
            .ok()
            .and_then(|guard| guard.latest.clone())
    }

    /// Blocks until a compile revision strictly greater than `after_revision` is published,
    /// the session stops, or `timeout` elapses. Zero-CPU event-driven wakeup via [`Condvar`].
    #[must_use]
    pub fn wait_for_update(
        &self,
        after_revision: u64,
        timeout: Duration,
    ) -> Option<(u64, TypstPreviewResult)> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.shared.lock().ok()?;
        loop {
            if let Some((rev, res)) = guard.latest.as_ref()
                && *rev > after_revision
            {
                return Some((*rev, res.clone()));
            }
            if !self.alive.load(Ordering::Acquire) || self.shutdown.load(Ordering::Acquire) {
                return None;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (next_guard, wait_res) = self.notify.wait_timeout(guard, remaining).ok()?;
            guard = next_guard;
            if wait_res.timed_out() {
                return guard
                    .latest
                    .as_ref()
                    .filter(|(rev, _)| *rev > after_revision)
                    .cloned();
            }
        }
    }

    /// Returns `true` if the background `typst watch` subprocess is still running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut guard) = self.child.try_lock()
            && let Some(child) = guard.as_mut()
            && let Ok(Some(_)) = child.try_wait()
        {
            self.alive.store(false, Ordering::Release);
            return false;
        }
        true
    }

    /// Immediately stops the background `typst watch` process and wakes all waiting `Condvar`
    /// listeners so callers holding an `Arc<TypstWatchSession>` exit with zero delay.
    ///
    /// Also used to hibernate background preview tabs: stopping the `typst.exe` process frees
    /// 100% of its compiler RAM immediately while leaving the already-rendered revision PNGs in
    /// `tmp_dir` intact until the session is dropped (when the preview tab is closed).
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::Release);
        self.alive.store(false, Ordering::Release);
        self.notify.notify_all();

        if let Ok(mut tx_guard) = self.tx.lock() {
            let _ = tx_guard.take();
        }
        if let Ok(mut child_guard) = self.child.lock()
            && let Some(mut child) = child_guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Hibernates this session by terminating its `typst.exe` subprocess (reclaiming 100% of its
    /// compiler memory immediately) while preserving the rendered pages on disk so switching back
    /// to this preview tab displays in `0 ms`.
    pub fn hibernate(&self) {
        self.stop();
    }

    /// Returns the path to the `typst` binary driving this watch session.
    #[must_use]
    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    /// Returns the clamped rasterization PPI (`72..=300`) configured for this watch session.
    #[must_use]
    pub fn ppi(&self) -> u32 {
        self.ppi
    }
}

impl Drop for TypstWatchSession {
    fn drop(&mut self) {
        self.stop();

        if let Ok(mut handle_guard) = self.writer_thread.lock()
            && let Some(handle) = handle_guard.take()
        {
            let _ = handle.join();
        }

        if let Ok(mut handle_guard) = self.monitor_thread.lock()
            && let Some(handle) = handle_guard.take()
        {
            let _ = handle.join();
        }

        let _ = std::fs::remove_file(&self.watched_input_path);
        if let Some(ecclesia_dir) = &self.created_ecclesia_dir {
            // Only removes `.ecclesia/` if it is now completely empty.
            let _ = std::fs::remove_dir(ecclesia_dir);
        }
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

/// Places the watched `.typ` file under `<working_dir>/.ecclesia/` when writable so `--root`
/// includes the file and relative assets resolve; otherwise falls back to `tmp_dir/live_preview.typ`.
fn prepare_watched_input(
    active_dir: Option<&Path>,
    tmp_dir: &Path,
    initial_source: &str,
    pid: u32,
    seq: u64,
) -> std::io::Result<(PathBuf, Option<PathBuf>, Option<PathBuf>)> {
    if let Some(dir) = active_dir {
        let ecclesia_dir = dir.join(".ecclesia");
        let existed = ecclesia_dir.exists();
        if std::fs::create_dir_all(&ecclesia_dir).is_ok() {
            let candidate = ecclesia_dir.join(format!("live_preview_{pid}_{seq}.typ"));
            if std::fs::write(&candidate, initial_source.as_bytes()).is_ok() {
                let created_dir = (!existed).then_some(ecclesia_dir);
                return Ok((candidate, Some(dir.to_path_buf()), created_dir));
            }
            if !existed {
                let _ = std::fs::remove_dir(&ecclesia_dir);
            }
        }
    }

    let fallback = tmp_dir.join("live_preview.typ");
    std::fs::write(&fallback, initial_source.as_bytes())?;
    Ok((fallback, None, None))
}

/// Coalesces rapid source updates and writes only changed buffers to the watched `.typ` file.
fn run_writer_loop(
    rx: mpsc::Receiver<String>,
    input_path: &Path,
    mut last_written: String,
    shutdown: &AtomicBool,
    shared: &Mutex<WatchSharedState>,
) {
    while let Ok(mut latest) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            latest = newer;
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        if latest == last_written {
            continue;
        }

        if write_source_with_retry(input_path, latest.as_bytes()).is_ok() {
            last_written = latest;
            if let Ok(mut guard) = shared.lock() {
                guard.last_write_instant = Some(Instant::now());
            }
        }
    }
}

/// Writes `bytes` to `path`, retrying briefly on transient Windows file-sharing locks while
/// `typst watch` reads the watched file.
fn write_source_with_retry(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..4 {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                if attempt < 3 {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("failed to write watched typst source")))
}

/// Owned configuration and synchronization handles for the background stderr monitor thread.
struct StderrMonitorContext {
    tmp_dir: PathBuf,
    output_template: PathBuf,
    binary_used: PathBuf,
    ppi: u32,
    shared: Arc<Mutex<WatchSharedState>>,
    notify: Arc<Condvar>,
    revision: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
}

/// Continuously monitors `typst watch` stderr lines and publishes rendered pages or diagnostics.
fn run_stderr_monitor<R: std::io::Read>(stderr: R, ctx: &StderrMonitorContext) {
    let mut reader = BufReader::new(stderr);
    let mut raw_line = String::new();
    let mut accumulated = String::new();
    let mut compile_started = Instant::now();
    let mut prev_max_mtime: Option<SystemTime> = None;
    let mut post_state = PostCompileState::None;

    loop {
        raw_line.clear();
        match reader.read_line(&mut raw_line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }

        if ctx.shutdown.load(Ordering::Acquire) {
            break;
        }

        for segment in raw_line.split('\r') {
            let stripped = strip_ansi_escapes(segment);
            let trimmed = stripped.trim();
            if trimmed.is_empty() {
                continue;
            }

            if trimmed.contains("compiled successfully")
                || trimmed.contains("compiled with warnings")
            {
                let has_warnings = trimmed.contains("compiled with warnings");
                let compile_time_ms = parse_watch_compile_time_ms(trimmed)
                    .unwrap_or_else(|| fallback_compile_time_ms(&ctx.shared, compile_started));
                let diagnostics = parse_cli_diagnostics(&accumulated);
                let awaiting_trailing_warnings = has_warnings && diagnostics.is_empty();
                accumulated.clear();

                let next_rev = ctx.revision.load(Ordering::Acquire).saturating_add(1);
                let (pages, batch_max_mtime) = collect_rendered_pages(
                    &ctx.tmp_dir,
                    &ctx.output_template,
                    ctx.ppi,
                    prev_max_mtime,
                    next_rev,
                );
                if let Some(max_t) = batch_max_mtime {
                    prev_max_mtime = Some(max_t);
                }

                let result = TypstPreviewResult {
                    pages,
                    diagnostics,
                    compile_time_ms,
                    binary_used: ctx.binary_used.clone(),
                    error_summary: None,
                };
                publish_result(&ctx.shared, &ctx.notify, &ctx.revision, result);
                post_state = if awaiting_trailing_warnings {
                    PostCompileState::Warnings
                } else {
                    PostCompileState::None
                };
            } else if trimmed.contains("compiled with errors") {
                let compile_time_ms = parse_watch_compile_time_ms(trimmed)
                    .unwrap_or_else(|| fallback_compile_time_ms(&ctx.shared, compile_started));
                let diagnostics = parse_cli_diagnostics(&accumulated);
                let awaiting_trailing_errors = accumulated.trim().is_empty();
                let error_summary = if awaiting_trailing_errors {
                    Some(trimmed.to_owned())
                } else {
                    Some(accumulated.trim().to_owned())
                };
                accumulated.clear();

                let result = TypstPreviewResult {
                    pages: Vec::new(),
                    diagnostics,
                    compile_time_ms,
                    binary_used: ctx.binary_used.clone(),
                    error_summary,
                };
                publish_result(&ctx.shared, &ctx.notify, &ctx.revision, result);
                post_state = if awaiting_trailing_errors {
                    PostCompileState::Error { compile_time_ms }
                } else {
                    PostCompileState::None
                };
            } else if trimmed.contains("compiling ...") {
                accumulated.clear();
                compile_started = Instant::now();
                post_state = PostCompileState::None;
            } else if trimmed.starts_with("watching ") || trimmed.starts_with("writing to ") {
                // Informational startup banner lines from `typst watch`.
            } else {
                append_bounded_line(&mut accumulated, stripped.trim_end_matches('\n'));

                match post_state {
                    PostCompileState::Error { compile_time_ms } => {
                        let diagnostics = parse_cli_diagnostics(&accumulated);
                        let summary_text = accumulated.trim();
                        let result = TypstPreviewResult {
                            pages: Vec::new(),
                            diagnostics,
                            compile_time_ms,
                            binary_used: ctx.binary_used.clone(),
                            error_summary: if summary_text.is_empty() {
                                None
                            } else {
                                Some(summary_text.to_owned())
                            },
                        };
                        publish_result(&ctx.shared, &ctx.notify, &ctx.revision, result);
                    }
                    PostCompileState::Warnings => {
                        let diagnostics = parse_cli_diagnostics(&accumulated);
                        if !diagnostics.is_empty() {
                            update_latest_diagnostics(
                                &ctx.shared,
                                &ctx.notify,
                                &ctx.revision,
                                diagnostics,
                            );
                        }
                    }
                    PostCompileState::None => {}
                }
            }
        }
    }

    ctx.alive.store(false, Ordering::Release);
    ctx.notify.notify_all();
}

/// Publishes a new [`TypstPreviewResult`] and increments the atomic revision counter.
fn publish_result(
    shared: &Mutex<WatchSharedState>,
    notify: &Condvar,
    revision: &AtomicU64,
    result: TypstPreviewResult,
) {
    if let Ok(mut guard) = shared.lock() {
        let next_rev = revision.fetch_add(1, Ordering::AcqRel).saturating_add(1);
        guard.latest = Some((next_rev, result));
        notify.notify_all();
    }
}

/// Updates diagnostics on the most recently published result (for warnings emitted after the
/// `compiled with warnings` status line) without discarding already-rendered pages.
fn update_latest_diagnostics(
    shared: &Mutex<WatchSharedState>,
    notify: &Condvar,
    revision: &AtomicU64,
    diagnostics: Vec<crate::backend::TypstDiagnostic>,
) {
    if let Ok(mut guard) = shared.lock()
        && let Some((rev_slot, result)) = guard.latest.as_mut()
    {
        result.diagnostics = diagnostics;
        let next_rev = revision.fetch_add(1, Ordering::AcqRel).saturating_add(1);
        *rev_slot = next_rev;
        notify.notify_all();
    }
}

/// Computes fallback elapsed compile time in milliseconds from the latest write or compile start.
fn fallback_compile_time_ms(shared: &Mutex<WatchSharedState>, compile_started: Instant) -> u64 {
    let origin = shared
        .lock()
        .ok()
        .and_then(|g| g.last_write_instant)
        .map_or(compile_started, |write_t| write_t.max(compile_started));
    u64::try_from(origin.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Appends one line to `buf` without exceeding [`MAX_ACCUMULATED_STDERR_BYTES`].
fn append_bounded_line(buf: &mut String, line: &str) {
    if buf.len().saturating_add(line.len()).saturating_add(1) > MAX_ACCUMULATED_STDERR_BYTES {
        return;
    }
    buf.push_str(line);
    buf.push('\n');
}

/// Scans `tmp_dir` for crisp `page-*.png` files, prunes stale trailing pages left over when the
/// document shrinks in page count, reads only the 24-byte PNG IHDR header for dimensions, and
/// publishes zero-copy hardlinks under `tmp_dir/rev-{render_rev}/page-{p}.png` so NSH's native
/// image loader decodes pages in ~3 ms with automatic revision cache-busting and zero cross-tab
/// collisions.
fn collect_rendered_pages(
    tmp_dir: &Path,
    output_template: &Path,
    ppi: u32,
    prev_max_mtime: Option<SystemTime>,
    render_rev: u64,
) -> (Vec<RenderedTypstPage>, Option<SystemTime>) {
    let mut discovered: Vec<(usize, PathBuf, Option<SystemTime>, usize)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(tmp_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && let Some(rest) = name.strip_prefix("page-")
                && let Some(num_str) = rest.strip_suffix(".png")
                && let Ok(page_num) = num_str.parse::<usize>()
            {
                let meta = entry.metadata().ok();
                let modified = meta.as_ref().and_then(|m| m.modified().ok());
                let byte_len = meta.map_or(0, |m| m.len() as usize);
                discovered.push((page_num, path, modified, byte_len));
            }
        }
    }

    discovered.sort_by_key(|(page_num, _, _, _)| *page_num);

    if discovered.is_empty() && output_template.is_file() {
        let meta = std::fs::metadata(output_template).ok();
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let byte_len = meta.map_or(0, |m| m.len() as usize);
        discovered.push((1, output_template.to_path_buf(), modified, byte_len));
    }

    let max_mtime = discovered
        .iter()
        .filter_map(|(_, _, modified, _)| *modified)
        .max();

    // Remove trailing stale `page-*.png` files left behind when a document shrinks (e.g. 3 -> 2).
    if let Some(max_t) = max_mtime {
        while discovered.len() > 1 {
            let is_stale = discovered
                .last()
                .and_then(|(_, _, modified, _)| *modified)
                .is_some_and(|file_t| {
                    let gap_stale = max_t
                        .duration_since(file_t)
                        .is_ok_and(|gap| gap > STALE_PAGE_GAP);
                    let prev_stale =
                        prev_max_mtime.is_some_and(|prev| max_t > prev && file_t <= prev);
                    gap_stale || prev_stale
                });
            if is_stale {
                if let Some((_, stale_path, _, _)) = discovered.pop() {
                    let _ = std::fs::remove_file(stale_path);
                }
            } else {
                break;
            }
        }
    }

    // Snapshot this compile revision into `tmp_dir/rev-{render_rev}/` using O(1) hardlinks
    // (fallback to copy) so NSH's image cache busts cleanly per revision without duplicating bytes.
    let rev_dir = tmp_dir.join(format!("rev-{render_rev}"));
    let rev_ready = std::fs::create_dir_all(&rev_dir).is_ok();

    let mut pages = Vec::with_capacity(discovered.len());
    for (page_index, (page_num, png_path, _, byte_len)) in discovered.into_iter().enumerate() {
        let (w_px, h_px) = read_png_header_dims_with_retry(&png_path).unwrap_or((1322, 1711));
        let published_path = if rev_ready {
            let dst = rev_dir.join(format!("page-{page_num}.png"));
            if link_or_copy_with_retry(&png_path, &dst) {
                dst
            } else {
                png_path
            }
        } else {
            png_path
        };
        pages.push(RenderedTypstPage::from_png_file(
            page_index,
            published_path,
            byte_len,
            w_px,
            h_px,
            ppi,
            render_rev,
        ));
    }

    // Prune older `rev-*` directories (keeping only current and immediately previous revision
    // briefly so in-flight image decodes never hit ENOENT).
    if render_rev > 2
        && let Ok(entries) = std::fs::read_dir(tmp_dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && let Some(old_rev_str) = name.strip_prefix("rev-")
                && let Ok(old_rev) = old_rev_str.parse::<u64>()
                && old_rev + 1 < render_rev
            {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }

    (pages, max_mtime)
}

/// Reads the opening 24-byte PNG IHDR header (retrying briefly if Windows is flushing) to extract
/// exact `(width_px, height_px)` in microseconds without decoding the full image.
fn read_png_header_dims_with_retry(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read as _;
    for attempt in 0..4 {
        if let Ok(mut file) = std::fs::File::open(path) {
            let mut buf = [0u8; 24];
            if file.read_exact(&mut buf).is_ok()
                && let Some(dims) = crate::dark_mode::read_png_dimensions(&buf)
            {
                return Some(dims);
            }
        }
        if attempt < 3 {
            thread::sleep(Duration::from_millis(5));
        }
    }
    None
}

/// Hardlinks `src` to `dst` (zero-copy O(1) on NTFS/APFS/ext4), falling back to `std::fs::copy`.
fn link_or_copy_with_retry(src: &Path, dst: &Path) -> bool {
    for attempt in 0..3 {
        let _ = std::fs::remove_file(dst);
        if std::fs::hard_link(src, dst).is_ok() || std::fs::copy(src, dst).is_ok() {
            return true;
        }
        if attempt < 2 {
            thread::sleep(Duration::from_millis(5));
        }
    }
    false
}

/// Strips ANSI CSI and simple escape sequences so status and diagnostic parsing works regardless
/// of terminal color settings.
fn strip_ansi_escapes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(_) => {
                    let _ = chars.next();
                }
                None => {}
            }
        } else {
            out.push(ch);
        }
    }

    out
}

/// Parses compile duration in milliseconds from a `typst watch` status line such as
/// `[12:34:56] compiled successfully in 18.42 ms` or `compiled successfully in 1.25 s`.
fn parse_watch_compile_time_ms(line: &str) -> Option<u64> {
    let compiled_idx = line.find("compiled")?;
    let after_compiled = &line[compiled_idx..];
    let in_idx = after_compiled.find(" in ")?;
    let rest = after_compiled[in_idx + 4..].trim();

    let mut parts = rest.split_whitespace();
    let num_token = parts.next()?;

    // Support both `"18.4 ms"` (separated) and `"18.4ms"` (attached).
    let split_at = num_token
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(num_token.len());
    let (num_str, unit_str) = if split_at < num_token.len() {
        (&num_token[..split_at], &num_token[split_at..])
    } else {
        (num_token, parts.next()?)
    };

    let value: f64 = num_str.parse().ok()?;
    let unit = unit_str.trim_end_matches(|c: char| !c.is_alphabetic() && c != 'µ' && c != 'μ');
    let ms = match unit {
        "ms" => value,
        "s" => value * 1_000.0,
        "µs" | "μs" | "us" => value / 1_000.0,
        "ns" => value / 1_000_000.0,
        _ => return None,
    };

    if !ms.is_finite() || ms < 0.0 {
        return None;
    }
    Some(ms.round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{DiagnosticSeverity, detect_typst_binary};

    #[test]
    fn parses_typst_watch_compile_durations_and_strips_ansi() {
        assert_eq!(
            parse_watch_compile_time_ms("[12:34:56] compiled successfully in 24.6 ms"),
            Some(25)
        );
        assert_eq!(
            parse_watch_compile_time_ms("[12:34:56] compiled successfully in 1.25 s"),
            Some(1250)
        );
        assert_eq!(
            parse_watch_compile_time_ms("[12:34:56] compiled with warnings in 850 µs"),
            Some(1)
        );
        assert_eq!(
            parse_watch_compile_time_ms("[12:34:56] compiled successfully in 12ms"),
            Some(12)
        );
        assert_eq!(
            parse_watch_compile_time_ms("[12:34:56] compiled with errors"),
            None
        );

        let colored = "\x1b[32m[12:34:56] compiled successfully in 9.4 ms\x1b[0m";
        let clean = strip_ansi_escapes(colored);
        assert_eq!(clean, "[12:34:56] compiled successfully in 9.4 ms");
        assert_eq!(parse_watch_compile_time_ms(&clean), Some(9));
    }

    #[test]
    fn watch_session_renders_initial_edit_error_and_cleans_up_on_drop() {
        let Some(typst) = detect_typst_binary(None) else {
            return;
        };

        let gate = NetGate::new(NetworkMode::Offline);
        let session = TypstWatchSession::start(
            &typst.path,
            None,
            "= Watch Test\nInitial version $a^2 + b^2 = c^2$.",
            96,
            &gate,
        )
        .unwrap();

        assert!(session.is_running());
        assert_eq!(session.binary_path(), typst.path.as_path());
        assert_eq!(session.ppi(), 96);

        let tmp_dir = session.tmp_dir.clone();
        let watched_input = session.watched_input_path.clone();
        assert!(tmp_dir.is_dir());
        assert!(watched_input.is_file());

        // Wait for initial compile to complete.
        let deadline = Instant::now() + Duration::from_secs(15);
        while session.revision() == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }

        let (rev1, first) = session
            .latest_result()
            .expect("expected initial watch compilation result");
        assert!(rev1 >= 1);
        assert!(first.error_summary.is_none());
        assert_eq!(first.pages.len(), 1);
        assert!(first.pages[0].width_px > 0);
        assert!(first.pages[0].height_px > 0);
        assert!(first.pages[0].is_file_png());
        assert!(
            first.pages[0]
                .svg_path
                .as_ref()
                .is_some_and(|p| p.is_file())
        );
        let first_src_uri = first.pages[0].image_source_uri(false);
        assert!(first_src_uri.ends_with(".png"));
        let first_light_uri = first.pages[0].load_display_data_uri(false);
        let first_dark_uri = first.pages[0].load_display_data_uri(true);
        assert!(first_light_uri.starts_with("data:image/png;base64,"));
        assert!(first_dark_uri.starts_with("data:image/png;base64,"));
        assert_ne!(first_light_uri, first_dark_uri);

        // Push an incremental edit and verify a new revision-isolated PNG is rendered cleanly.
        session.update_source(
            "= Watch Test Updated\nSecond paragraph with #text(fill: blue)[colored heading].",
        );

        let edit_deadline = Instant::now() + Duration::from_secs(15);
        while session.revision() <= rev1 && Instant::now() < edit_deadline {
            thread::sleep(Duration::from_millis(20));
        }

        let (rev2, second) = session
            .latest_result()
            .expect("expected updated watch compilation result");
        assert!(rev2 > rev1);
        assert!(second.error_summary.is_none());
        assert_eq!(second.pages.len(), 1);
        assert_ne!(second.pages[0].image_source_uri(false), first_src_uri);
        assert_eq!(
            second.pages[0].unique_page_key(),
            first.pages[0].unique_page_key(),
            "same document keeps stable page identity across edits"
        );
        assert_ne!(
            second.pages[0].load_display_data_uri(false),
            first_light_uri
        );

        // Push a broken edit and confirm live error diagnostics are surfaced.
        session.update_source("= Broken\n#nonexistent_watch_symbol(1, 2");
        let err_deadline = Instant::now() + Duration::from_secs(15);
        let mut saw_error = false;
        while Instant::now() < err_deadline {
            if let Some((rev, res)) = session.latest_result()
                && rev > rev2
                && res.error_summary.is_some()
                && res
                    .diagnostics
                    .iter()
                    .any(|d| d.severity == DiagnosticSeverity::Error)
            {
                saw_error = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            saw_error,
            "expected watch session to publish error diagnostics"
        );

        // Hibernating stops `typst.exe` immediately while keeping rendered PNGs intact on disk.
        let cached_png = second.pages[0].svg_path.clone().unwrap();
        session.hibernate();
        assert!(!session.is_running());
        assert!(
            cached_png.is_file(),
            "hibernation must keep rendered PNG on disk for 0ms tab return"
        );

        // Drop session and verify complete cleanup.
        drop(session);
        assert!(
            !tmp_dir.exists(),
            "expected watch temp dir to be removed on drop"
        );
        assert!(
            !watched_input.exists(),
            "expected watched input file to be removed on drop"
        );
    }

    #[test]
    fn two_typst_documents_have_distinct_page_keys_and_never_bundle() {
        let p1 = RenderedTypstPage::from_png_file(
            0,
            PathBuf::from(r"C:\temp\ecclesia_typst_watch_1_0\rev-1\page-1.png"),
            1024,
            1200,
            1600,
            160,
            1,
        );
        let p2 = RenderedTypstPage::from_png_file(
            0,
            PathBuf::from(r"C:\temp\ecclesia_typst_watch_1_1\rev-1\page-1.png"),
            1024,
            1200,
            1600,
            160,
            1,
        );
        assert_ne!(
            p1.unique_page_key(),
            p2.unique_page_key(),
            "two open Typst documents must never share a page identity key"
        );
        assert_ne!(p1.image_source_uri(false), p2.image_source_uri(false));
    }
}
