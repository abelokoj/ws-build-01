//! Compiler backend trait boundary (`TypstCompilerBackend`) and subprocess `typst` / `tinymist`
//! fallback driver ready to pair with direct in-process `typst` crate integration.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use base64::Engine as _;
use ecclesia_net::{NetGate, NetworkMode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::TinymistConfig;
use crate::dark_mode::PreviewBackgroundTheme;
use crate::export::{CompilerDriverKind, ExportError, ExportFormat, build_compile_args};
use crate::preview_sync::{PreviewSpatialIndex, SourceSpan};
use crate::tools::{ProfileSample, extract_typst_labels, extract_typst_outline};

/// Errors produced when compiling, querying, or managing a Typst compiler backend.
#[derive(Debug, Error)]
pub enum BackendError {
    /// Failed to validate export format or construct compiler arguments.
    #[error("export configuration error: {0}")]
    Export(#[from] ExportError),
    /// Failed to spawn or communicate with the external `typst` / `tinymist` binary.
    #[error("failed to execute `{binary}`: {source}")]
    ProcessSpawn {
        /// Executable path or name attempted.
        binary: String,
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Compiler exited with a non-zero status code.
    #[error("compiler `{binary}` exited with status {code:?}: {stderr}")]
    CompilationFailed {
        /// Executable that ran.
        binary: String,
        /// Exit code if terminated normally.
        code: Option<i32>,
        /// Captured standard error output.
        stderr: String,
    },
    /// Operation was blocked by Ecclesia's Air-Gapped Offline Mode.
    #[error("operation blocked in Air-Gapped Offline Mode: {0}")]
    OfflineBlocked(String),
}

/// Severity level of a Typst compiler diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticSeverity {
    /// Fatal compilation error.
    Error,
    /// Non-fatal compiler or lint warning.
    Warning,
    /// Informational hint or suggestion.
    Hint,
}

/// Structured diagnostic emitted by a [`TypstCompilerBackend`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypstDiagnostic {
    /// Diagnostic severity.
    pub severity: DiagnosticSeverity,
    /// Primary diagnostic message.
    pub message: String,
    /// Optional source location.
    pub span: Option<SourceSpan>,
    /// Additional fix-it hints emitted by Typst.
    pub hints: Vec<String>,
}

/// Metadata for one compiled page produced by a [`TypstCompilerBackend`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledPageMeta {
    /// 0-based page index.
    pub page_index: usize,
    /// Page width in Typst points (`pt`).
    pub width_pt: f32,
    /// Page height in Typst points (`pt`).
    pub height_pt: f32,
    /// Optional rendered SVG or vector frame payload.
    pub vector_payload: Option<String>,
}

/// Aggregate result returned by [`TypstCompilerBackend::compile_document`].
#[derive(Debug, Clone, Default)]
pub struct CompileOutput {
    /// Compiler errors, warnings, and hints.
    pub diagnostics: Vec<TypstDiagnostic>,
    /// Rendered page metadata (populated by in-process or SVG preview drivers).
    pub pages: Vec<CompiledPageMeta>,
    /// Bidirectional Preview <-> Source spatial index populated from rendered frames.
    pub spatial_index: PreviewSpatialIndex,
    /// Path to the emitted export artifact, if written to disk.
    pub output_artifact: Option<PathBuf>,
    /// Captured stdout payload (for example, `typst query` JSON/YAML output).
    pub stdout_payload: Option<String>,
    /// End-to-end compilation wall time in milliseconds.
    pub compile_time_ms: u64,
    /// Optional profiling spans suitable for [`crate::tools::export_speedscope_json`].
    pub profile_samples: Vec<ProfileSample>,
}

/// Document statistics reported for `tinymist.getDocumentMetrics` and status bar formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DocumentMetrics {
    /// Approximate prose word count.
    pub word_count: usize,
    /// Total Unicode scalar character count.
    pub char_count: usize,
    /// Compiled page count.
    pub page_count: usize,
    /// Number of markup headings (`=`, `==`, ...).
    pub heading_count: usize,
    /// Number of `<label>` definitions.
    pub label_count: usize,
    /// Number of `@ref` / citation usages.
    pub reference_count: usize,
}

/// Clean trait boundary decoupling `ecclesia-typst` from any specific compiler implementation.
///
/// Implemented by [`SubprocessTypstBackend`] today and designed so an in-process native
/// `typst` / `tinymist` crate backend can drop in without altering callers.
pub trait TypstCompilerBackend: Send + Sync {
    /// Human-readable backend identifier (e.g. `"subprocess-typst"` or `"native-typst"`).
    fn backend_name(&self) -> &'static str;

    /// Compiles or queries `entry` according to `config` and `format`, writing outputs to `output_path`.
    fn compile_document(
        &self,
        entry: &Path,
        config: &TinymistConfig,
        format: &ExportFormat,
        output_path: &Path,
    ) -> Result<CompileOutput, BackendError>;

    /// Computes live document metrics for `source` and `page_count`.
    fn compute_metrics(&self, source: &str, page_count: usize) -> DocumentMetrics {
        compute_typst_document_metrics(source, page_count)
    }

    /// Clears backend-managed compilation or package caches (`tinymist.clearCache`).
    fn clear_cache(&self) -> Result<(), BackendError>;
}

/// Computes offline document metrics directly from Typst source text.
#[must_use]
pub fn compute_typst_document_metrics(source: &str, page_count: usize) -> DocumentMetrics {
    let outline = extract_typst_outline(source);
    let labels = extract_typst_labels(source);
    let word_count = source
        .split_whitespace()
        .filter(|tok| tok.chars().any(char::is_alphanumeric))
        .count();

    DocumentMetrics {
        word_count,
        char_count: source.chars().count(),
        page_count,
        heading_count: outline.len(),
        label_count: labels.definitions.len(),
        reference_count: labels.references.len(),
    }
}

/// Subprocess fallback driver invoking local `typst` or `tinymist` executables while
/// honoring [`NetGate`] Air-Gapped Offline Mode and custom offline package cache paths.
#[derive(Debug, Clone)]
pub struct SubprocessTypstBackend {
    typst_binary: PathBuf,
    tinymist_binary: PathBuf,
    package_cache_dir: Option<PathBuf>,
    net_gate: NetGate,
}

impl Default for SubprocessTypstBackend {
    fn default() -> Self {
        Self::new(NetGate::default())
    }
}

impl SubprocessTypstBackend {
    /// Creates a subprocess driver bound to `net_gate` using `typst` and `tinymist` from `PATH`.
    #[must_use]
    pub fn new(net_gate: NetGate) -> Self {
        Self {
            typst_binary: PathBuf::from("typst"),
            tinymist_binary: PathBuf::from("tinymist"),
            package_cache_dir: None,
            net_gate,
        }
    }

    /// Overrides the `typst` executable path.
    #[must_use]
    pub fn with_typst_binary(mut self, binary: PathBuf) -> Self {
        self.typst_binary = binary;
        self
    }

    /// Overrides the `tinymist` executable path.
    #[must_use]
    pub fn with_tinymist_binary(mut self, binary: PathBuf) -> Self {
        self.tinymist_binary = binary;
        self
    }

    /// Configures an explicit offline package cache directory (`TYPST_PACKAGE_CACHE_PATH`).
    #[must_use]
    pub fn with_package_cache_dir(mut self, cache_dir: PathBuf) -> Self {
        self.package_cache_dir = Some(cache_dir);
        self
    }

    /// Resolves which executable path will be invoked for a given driver kind and config.
    #[must_use]
    pub fn resolve_binary(&self, driver: CompilerDriverKind, config: &TinymistConfig) -> PathBuf {
        if let Some(override_path) = &config.server_path {
            return override_path.clone();
        }
        match driver {
            CompilerDriverKind::TypstCli => self.typst_binary.clone(),
            CompilerDriverKind::TinymistCli => self.tinymist_binary.clone(),
        }
    }
}

impl TypstCompilerBackend for SubprocessTypstBackend {
    fn backend_name(&self) -> &'static str {
        "subprocess-typst"
    }

    fn compile_document(
        &self,
        entry: &Path,
        config: &TinymistConfig,
        format: &ExportFormat,
        output_path: &Path,
    ) -> Result<CompileOutput, BackendError> {
        let invocation = build_compile_args(config, entry, format, output_path)?;
        let binary = self.resolve_binary(invocation.driver, config);
        let binary_label = binary.to_string_lossy().into_owned();

        let mut cmd = Command::new(&binary);
        cmd.args(&invocation.args);
        configure_background_command(&mut cmd);
        if let Some(cache) = &self.package_cache_dir {
            cmd.env("TYPST_PACKAGE_CACHE_PATH", cache);
        }
        if self.net_gate.mode() == NetworkMode::Offline {
            apply_offline_env(&mut cmd);
            log::debug!("running `{binary_label}` in Air-Gapped Offline Mode");
        }

        let started = Instant::now();
        let output = cmd.output().map_err(|source| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source,
        })?;
        let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let compile_time_ms = elapsed_us / 1_000;

        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let mut diagnostics = parse_cli_diagnostics(&stderr);
        for warn in invocation.warnings {
            diagnostics.push(TypstDiagnostic {
                severity: DiagnosticSeverity::Warning,
                message: warn,
                span: None,
                hints: Vec::new(),
            });
        }

        if !output.status.success() {
            return Err(BackendError::CompilationFailed {
                binary: binary_label,
                code: output.status.code(),
                stderr,
            });
        }

        let stdout_payload = if output.stdout.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        };

        let output_artifact = match format {
            ExportFormat::Query { .. } => None,
            _ => Some(output_path.to_path_buf()),
        };

        Ok(CompileOutput {
            diagnostics,
            pages: Vec::new(),
            spatial_index: PreviewSpatialIndex::new(),
            output_artifact,
            stdout_payload,
            compile_time_ms,
            profile_samples: vec![ProfileSample {
                name: format!("{}::compile", self.backend_name()),
                file: Some(entry.to_string_lossy().into_owned()),
                line: Some(1),
                col: Some(1),
                start_us: 0,
                end_us: elapsed_us,
            }],
        })
    }

    fn clear_cache(&self) -> Result<(), BackendError> {
        log::debug!("SubprocessTypstBackend::clear_cache requested (stateless driver)");
        Ok(())
    }
}

/// Parses diagnostic lines emitted by `typst` / `tinymist` CLI stderr output.
#[must_use]
pub fn parse_cli_diagnostics(stderr: &str) -> Vec<TypstDiagnostic> {
    static LOC_RE: OnceLock<Option<regex::Regex>> = OnceLock::new();

    let mut diagnostics = Vec::new();
    let loc_re = LOC_RE
        .get_or_init(|| regex::Regex::new(r"^\s*┌─\s+(.+?):(\d+):(\d+)\s*$").ok())
        .as_ref();

    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(msg) = trimmed.strip_prefix("error:") {
            diagnostics.push(TypstDiagnostic {
                severity: DiagnosticSeverity::Error,
                message: msg.trim().to_owned(),
                span: None,
                hints: Vec::new(),
            });
        } else if let Some(msg) = trimmed.strip_prefix("warning:") {
            diagnostics.push(TypstDiagnostic {
                severity: DiagnosticSeverity::Warning,
                message: msg.trim().to_owned(),
                span: None,
                hints: Vec::new(),
            });
        } else if let Some(hint) = trimmed.strip_prefix("hint:") {
            if let Some(last) = diagnostics.last_mut() {
                last.hints.push(hint.trim().to_owned());
            } else {
                diagnostics.push(TypstDiagnostic {
                    severity: DiagnosticSeverity::Hint,
                    message: hint.trim().to_owned(),
                    span: None,
                    hints: Vec::new(),
                });
            }
        } else if let Some(re) = loc_re
            && let Some(caps) = re.captures(line)
            && let Some(last) = diagnostics.last_mut()
            && last.span.is_none()
            && let (Some(file), Some(line_m), Some(col_m)) = (caps.get(1), caps.get(2), caps.get(3))
            && let (Ok(line_no), Ok(col_no)) = (
                line_m.as_str().parse::<usize>(),
                col_m.as_str().parse::<usize>(),
            )
        {
            last.span = Some(SourceSpan {
                file: PathBuf::from(file.as_str().trim()),
                start_byte: 0,
                end_byte: 0,
                line: line_no,
                col: col_no,
            });
        }
    }

    diagnostics
}

/// How a local `typst` or `tinymist` executable path was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolSource {
    /// Explicitly configured by the user (e.g. pasted path override in settings).
    UserSetting,
    /// Discovered via the process `PATH` environment variable.
    SystemPath,
    /// Discovered in a platform well-known installation directory.
    KnownInstallDir,
}

/// A detected local `typst` or `tinymist` executable and its probed version banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedTool {
    /// Resolved filesystem path to the executable.
    pub path: PathBuf,
    /// First non-empty trimmed stdout line reported by `<binary> --version`, if available.
    pub version: Option<String>,
    /// Origin from which this executable path was resolved.
    pub source: ToolSource,
}

/// Normalizes a user-pasted binary path string into a [`PathBuf`].
///
/// Trims surrounding whitespace, strips matching surrounding double (`"..."`) or single (`'...'`)
/// quotes (such as Windows "Copy as path" output), trims again, and rejects empty strings.
#[must_use]
pub fn normalize_user_binary_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let unquoted = if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        trimmed[1..trimmed.len() - 1].trim()
    } else {
        trimmed
    };

    if unquoted.is_empty() {
        None
    } else {
        Some(PathBuf::from(unquoted))
    }
}

/// Configures `cmd` so background invocations do not flash a console window on Windows.
pub(crate) fn configure_background_command(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

/// Applies Air-Gapped Offline Mode environment variables to a child compiler/LSP process.
///
/// Sets `TYPST_OFFLINE=1`, routes all HTTP(S)/ALL proxy variables to an unroutable loopback
/// discard address (`http://127.0.0.1:0`), and clears `NO_PROXY`/`no_proxy` so stock `typst`
/// cannot download packages over HTTPS.
pub(crate) fn apply_offline_env(cmd: &mut Command) {
    cmd.env("TYPST_OFFLINE", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:0")
        .env("HTTPS_PROXY", "http://127.0.0.1:0")
        .env("ALL_PROXY", "http://127.0.0.1:0")
        .env("http_proxy", "http://127.0.0.1:0")
        .env("https_proxy", "http://127.0.0.1:0")
        .env("all_proxy", "http://127.0.0.1:0")
        .env("NO_PROXY", "")
        .env("no_proxy", "");
}

/// Probes `<binary> --version` safely and returns the first non-empty trimmed stdout line.
fn probe_tool_version(binary: &Path) -> Option<String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--version").stdin(Stdio::null());
    configure_background_command(&mut cmd);

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// Searches the process `PATH` environment variable for `binary_name`.
fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        #[cfg(target_os = "windows")]
        {
            let exe_candidate = dir.join(format!("{binary_name}.exe"));
            if exe_candidate.is_file() {
                return Some(exe_candidate);
            }
            let bare_candidate = dir.join(binary_name);
            if bare_candidate.is_file() {
                return Some(bare_candidate);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let candidate = dir.join(binary_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Returns platform well-known install candidate paths for `binary_name`.
fn known_install_candidates(binary_name: &str) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    #[cfg(target_os = "windows")]
    {
        let exe_name = format!("{binary_name}.exe");
        candidates.push(
            PathBuf::from(r"C:\Program Files")
                .join(binary_name)
                .join(&exe_name),
        );
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join(binary_name)
                    .join(&exe_name),
            );
        }
        if let Some(user_profile) = std::env::var_os("USERPROFILE") {
            let profile = PathBuf::from(user_profile);
            candidates.push(profile.join(".cargo").join("bin").join(&exe_name));
            candidates.push(profile.join("scoop").join("shims").join(&exe_name));
        }
    }

    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin").join(binary_name));
        candidates.push(PathBuf::from("/usr/local/bin").join(binary_name));
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(
                PathBuf::from(home)
                    .join(".cargo")
                    .join("bin")
                    .join(binary_name),
            );
        }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        candidates.push(PathBuf::from("/usr/bin").join(binary_name));
        candidates.push(PathBuf::from("/usr/local/bin").join(binary_name));
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(
                PathBuf::from(home)
                    .join(".cargo")
                    .join("bin")
                    .join(binary_name),
            );
        }
    }

    candidates
}

/// Resolves a CLI tool binary via explicit user override, `PATH`, or well-known install directories.
fn detect_tool_binary(binary_name: &str, configured: Option<&str>) -> Option<DetectedTool> {
    if let Some(raw) = configured
        && let Some(user_path) = normalize_user_binary_path(raw)
    {
        if user_path.is_file() {
            let version = probe_tool_version(&user_path);
            return Some(DetectedTool {
                path: user_path,
                version,
                source: ToolSource::UserSetting,
            });
        }
        return None;
    }

    if let Some(path) = find_in_path(binary_name) {
        let version = probe_tool_version(&path);
        return Some(DetectedTool {
            path,
            version,
            source: ToolSource::SystemPath,
        });
    }

    for candidate in known_install_candidates(binary_name) {
        if candidate.is_file() {
            let version = probe_tool_version(&candidate);
            return Some(DetectedTool {
                path: candidate,
                version,
                source: ToolSource::KnownInstallDir,
            });
        }
    }

    None
}

/// Detects the local `typst` CLI executable.
///
/// If `configured` is non-empty after normalization, checks that exact path and returns `None`
/// if it does not exist on disk. When `configured` is `None` or empty/whitespace, searches `PATH`
/// followed by platform well-known installation directories.
#[must_use]
pub fn detect_typst_binary(configured: Option<&str>) -> Option<DetectedTool> {
    detect_tool_binary("typst", configured)
}

/// Detects the local `tinymist` executable.
///
/// If `configured` is non-empty after normalization, checks that exact path and returns `None`
/// if it does not exist on disk. When `configured` is `None` or empty/whitespace, searches `PATH`
/// followed by platform well-known installation directories.
#[must_use]
pub fn detect_tinymist_binary(configured: Option<&str>) -> Option<DetectedTool> {
    detect_tool_binary("tinymist", configured)
}

/// Lists deduplicated, sorted font family names discovered by `<typst_binary> fonts`.
///
/// When `working_dir` is `Some(dir)` and points to an existing directory, passes `--font-path <dir>`
/// so project-local fonts are included alongside system and bundled Typst fonts. Returns an empty
/// list if the binary cannot be spawned or exits unsuccessfully.
#[must_use]
pub fn list_available_typst_fonts(typst_binary: &Path, working_dir: Option<&Path>) -> Vec<String> {
    let mut cmd = Command::new(typst_binary);
    cmd.arg("fonts").stdin(Stdio::null());
    if let Some(dir) = working_dir.filter(|d| d.is_dir()) {
        cmd.arg("--font-path").arg(dir);
    }
    configure_background_command(&mut cmd);

    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    let fonts: std::collections::BTreeSet<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();

    fonts.into_iter().collect()
}

/// Reference-counted straight-RGBA8 pixel buffer (`width * height * 4` bytes) rasterized in memory
/// by `typst_render::render` and uploaded directly to NSH `ImageSrc::rgba` with zero PNG encoding,
/// zero disk I/O, and zero PNG decoding.
#[derive(Clone)]
pub struct RgbaPageBuffer {
    /// Physical pixel width (`> 0`).
    pub width: u32,
    /// Physical pixel height (`> 0`).
    pub height: u32,
    /// Deterministic 128-bit fingerprint of `(frame_hash, scale_bucket, theme, preserve_images)`
    /// allowing `O(1)` equality checks and GPU texture cache reuse across edits.
    pub content_hash: u128,
    /// Immutable straight-RGBA8 pixel bytes (`width * height * 4` bytes).
    pub pixels: Arc<[u8]>,
}

impl RgbaPageBuffer {
    /// Validates dimensions and byte length (`width * height * 4`) and constructs a shared
    /// [`RgbaPageBuffer`]. Returns `None` if either dimension is zero or `pixels.len()` mismatches.
    #[must_use]
    pub fn new(width: u32, height: u32, content_hash: u128, pixels: Arc<[u8]>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let expected_len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if pixels.len() != expected_len {
            return None;
        }
        Some(Self {
            width,
            height,
            content_hash,
            pixels,
        })
    }
}

impl PartialEq for RgbaPageBuffer {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.content_hash == other.content_hash
    }
}

impl Eq for RgbaPageBuffer {}

impl fmt::Debug for RgbaPageBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RgbaPageBuffer")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("content_hash", &format_args!("{:#034x}", self.content_hash))
            .field("bytes", &self.pixels.len())
            .finish()
    }
}

/// High-resolution cropped horizontal band (`y0_pt..y1_pt`) of a single Typst page rasterized at
/// exact 1:1 physical device pixels (`pixel_per_pt` up to `6.0` = `432 PPI`), overlaid over a
/// compact full-page base image so `200%–300%` HiDPI zoom stays native-PDF sharp while keeping
/// memory usage tiny.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPageBand {
    /// 0-based page index in document order.
    pub page_index: usize,
    /// Band top edge in Typst points (`y0_pt * 100` integer hundredths for `Eq`).
    pub y0_pt_x100: u32,
    /// Band bottom edge in Typst points (`y1_pt * 100` integer hundredths for `Eq`).
    pub y1_pt_x100: u32,
    /// Rasterization scale bucket (`(pixel_per_pt * 100.0).round()`).
    pub scale_bucket: u32,
    /// Monotonic compile revision that produced this band.
    pub render_rev: u64,
    /// Straight-RGBA8 light-mode pixel buffer for `[y0_pt..y1_pt]`.
    pub rgba_buffer: RgbaPageBuffer,
    /// Optional worker-precomputed themed straight-RGBA8 pixel buffer for
    /// `(effective_theme, preserve_images)`.
    pub themed_rgba_buffer: Option<(PreviewBackgroundTheme, bool, RgbaPageBuffer)>,
}

impl RenderedPageBand {
    /// Band top edge in Typst points (`pt`).
    #[must_use]
    pub fn y0_pt(&self) -> f32 {
        self.y0_pt_x100 as f32 / 100.0
    }

    /// Band bottom edge in Typst points (`pt`).
    #[must_use]
    pub fn y1_pt(&self) -> f32 {
        self.y1_pt_x100 as f32 / 100.0
    }

    /// Band height in Typst points (`pt`).
    #[must_use]
    pub fn height_pt(&self) -> f32 {
        (self.y1_pt() - self.y0_pt()).max(0.01)
    }

    /// Returns `true` when this band already covers `[need_y0_pt..need_y1_pt]` at a scale within
    /// `tolerance_bucket` of `target_scale_bucket`.
    #[must_use]
    pub fn covers(&self, need_y0_pt: f32, need_y1_pt: f32, target_scale_bucket: u32) -> bool {
        let scale_ok = self.scale_bucket.abs_diff(target_scale_bucket) <= 12;
        scale_ok && self.y0_pt() <= need_y0_pt + 2.0 && self.y1_pt() >= need_y1_pt - 2.0
    }

    /// Attaches a worker-precomputed themed straight-RGBA8 pixel buffer for
    /// `(theme, preserve_images)`.
    pub fn set_themed_rgba(
        &mut self,
        theme: PreviewBackgroundTheme,
        preserve_images: bool,
        buffer: RgbaPageBuffer,
    ) {
        self.themed_rgba_buffer = Some((theme, preserve_images, buffer));
    }

    /// Total RGBA pixel bytes currently resident in RAM for this band.
    #[must_use]
    pub fn rgba_memory_bytes(&self) -> usize {
        self.rgba_buffer.pixels.len()
            + self
                .themed_rgba_buffer
                .as_ref()
                .map_or(0, |(_, _, b)| b.pixels.len())
    }
}

/// One Typst page rendered for live preview (either zero-PNG in-memory straight RGBA8 pixels,
/// disk-backed vector SVG/PNG files, or inline light/dark `data:` URIs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedTypstPage {
    /// 0-based page index in document order.
    pub page_index: usize,
    /// Raw byte length of the rendered image/SVG/RGBA payload.
    pub png_bytes_len: usize,
    /// Natural width in pixels (or rounded Typst points for vector SVG pages).
    pub width_px: u32,
    /// Natural height in pixels (or rounded Typst points for vector SVG pages).
    pub height_px: u32,
    /// Exact Typst page width in points (`width_pt * 100` stored as integer tenths-of-pt for `Eq`).
    #[serde(default)]
    pub width_pt_x100: u32,
    /// Exact Typst page height in points (`height_pt * 100` stored as integer tenths-of-pt for `Eq`).
    #[serde(default)]
    pub height_pt_x100: u32,
    /// Optional disk path to a live vector `.svg` or `.png` page emitted by subprocess `typst watch`.
    #[serde(default)]
    pub svg_path: Option<PathBuf>,
    /// Monotonic compile revision stamped on this page so reactive image closures refresh in place.
    #[serde(default)]
    pub render_rev: u64,
    /// Inline light-mode `data:image/png;base64,...` or `data:image/svg+xml;base64,...` URI.
    pub data_uri: String,
    /// Inline hue-preserving dark-mode `data:` URI.
    pub dark_data_uri: String,
    /// Direct in-memory straight-RGBA8 pixel buffer (light mode) uploaded directly to NSH
    /// `ImageSrc::rgba` with zero PNG compression and zero disk I/O.
    #[serde(skip)]
    pub rgba_buffer: Option<RgbaPageBuffer>,
    /// Optional worker-precomputed themed straight-RGBA8 pixel buffer for
    /// `(effective_theme, preserve_images)` so tinted/dark reading themes switch in ~1 ms with
    /// zero UI-thread work and zero disk sidecars.
    #[serde(skip)]
    pub themed_rgba_buffer: Option<(PreviewBackgroundTheme, bool, RgbaPageBuffer)>,
    /// Optional exact-1:1 physical-pixel viewport band overlaid on top of the compact base page
    /// at high zoom (`200%–300%` HiDPI) for native-PDF sharpness with minimal RAM.
    #[serde(skip)]
    pub crisp_band: Option<RenderedPageBand>,
}

impl RenderedTypstPage {
    /// Creates a zero-PNG, zero-disk in-memory RGBA page descriptor backed by `rgba_buffer`.
    #[must_use]
    pub fn from_rgba_buffer(
        page_index: usize,
        rgba_buffer: RgbaPageBuffer,
        width_pt: f32,
        height_pt: f32,
        render_rev: u64,
    ) -> Self {
        let w_pt = width_pt.max(1.0);
        let h_pt = height_pt.max(1.0);
        Self {
            page_index,
            png_bytes_len: rgba_buffer.pixels.len(),
            width_px: rgba_buffer.width,
            height_px: rgba_buffer.height,
            width_pt_x100: (w_pt * 100.0).round() as u32,
            height_pt_x100: (h_pt * 100.0).round() as u32,
            svg_path: None,
            render_rev,
            data_uri: String::new(),
            dark_data_uri: String::new(),
            rgba_buffer: Some(rgba_buffer),
            themed_rgba_buffer: None,
            crisp_band: None,
        }
    }

    /// Creates a lightweight vector SVG page descriptor backed by `svg_path` on disk.
    #[must_use]
    pub fn from_svg_file(
        page_index: usize,
        svg_path: PathBuf,
        svg_bytes_len: usize,
        width_pt: f32,
        height_pt: f32,
        render_rev: u64,
    ) -> Self {
        let w_pt = width_pt.max(1.0);
        let h_pt = height_pt.max(1.0);
        Self {
            page_index,
            png_bytes_len: svg_bytes_len,
            width_px: w_pt.round().max(1.0) as u32,
            height_px: h_pt.round().max(1.0) as u32,
            width_pt_x100: (w_pt * 100.0).round() as u32,
            height_pt_x100: (h_pt * 100.0).round() as u32,
            svg_path: Some(svg_path),
            render_rev,
            data_uri: String::new(),
            dark_data_uri: String::new(),
            rgba_buffer: None,
            themed_rgba_buffer: None,
            crisp_band: None,
        }
    }

    /// Creates a lightweight direct-disk PNG page descriptor emitted by `typst watch --format png`.
    #[must_use]
    pub fn from_png_file(
        page_index: usize,
        png_path: PathBuf,
        png_bytes_len: usize,
        width_px: u32,
        height_px: u32,
        ppi: u32,
        render_rev: u64,
    ) -> Self {
        let eff_ppi = ppi.max(72) as f32;
        let w_px = width_px.max(1);
        let h_px = height_px.max(1);
        let w_pt = (w_px as f32 * 72.0 / eff_ppi).max(1.0);
        let h_pt = (h_px as f32 * 72.0 / eff_ppi).max(1.0);
        Self {
            page_index,
            png_bytes_len,
            width_px: w_px,
            height_px: h_px,
            width_pt_x100: (w_pt * 100.0).round() as u32,
            height_pt_x100: (h_pt * 100.0).round() as u32,
            svg_path: Some(png_path),
            render_rev,
            data_uri: String::new(),
            dark_data_uri: String::new(),
            rgba_buffer: None,
            themed_rgba_buffer: None,
            crisp_band: None,
        }
    }

    /// Creates a lightweight un-rasterized page placeholder with exact Typst point dimensions so
    /// multi-page documents (50–500+ pages) display page 1 in `< 200 ms` and rasterize off-screen
    /// pages lazily on demand as the user scrolls.
    #[must_use]
    pub fn lazy_placeholder(
        page_index: usize,
        width_pt: f32,
        height_pt: f32,
        render_rev: u64,
    ) -> Self {
        let w = width_pt.max(1.0);
        let h = height_pt.max(1.0);
        Self {
            page_index,
            png_bytes_len: 0,
            width_px: w.round().max(1.0) as u32,
            height_px: h.round().max(1.0) as u32,
            width_pt_x100: (w * 100.0).round() as u32,
            height_pt_x100: (h * 100.0).round() as u32,
            svg_path: None,
            render_rev,
            data_uri: String::new(),
            dark_data_uri: String::new(),
            rgba_buffer: None,
            themed_rgba_buffer: None,
            crisp_band: None,
        }
    }

    /// Returns `true` when this page already has rendered pixels (in-memory RGBA, disk PNG/SVG, or
    /// inline `data:` URI).
    #[must_use]
    pub fn is_rendered(&self) -> bool {
        self.rgba_buffer.is_some() || self.svg_path.is_some() || !self.data_uri.is_empty()
    }

    /// Returns `true` when this page is backed by a direct in-memory straight-RGBA8 pixel buffer.
    #[must_use]
    pub fn is_rgba(&self) -> bool {
        self.rgba_buffer.is_some()
    }

    /// Attaches a worker-precomputed themed straight-RGBA8 pixel buffer for
    /// `(theme, preserve_images)`.
    pub fn set_themed_rgba(
        &mut self,
        theme: PreviewBackgroundTheme,
        preserve_images: bool,
        buffer: RgbaPageBuffer,
    ) {
        self.themed_rgba_buffer = Some((theme, preserve_images, buffer));
    }

    /// Drops resident in-memory RGBA pixel buffers (`rgba_buffer`, `themed_rgba_buffer`, and
    /// `crisp_band`) for off-screen pages while preserving exact Typst point dimensions and
    /// compile revision so the page stays a zero-RAM lazy placeholder until scrolled back into view.
    pub fn evict_rgba_buffers(&mut self) {
        if self.rgba_buffer.is_some()
            || self.themed_rgba_buffer.is_some()
            || self.crisp_band.is_some()
        {
            self.rgba_buffer = None;
            self.themed_rgba_buffer = None;
            self.crisp_band = None;
            if self.svg_path.is_none() && self.data_uri.is_empty() {
                self.png_bytes_len = 0;
            }
        }
    }

    /// Total in-memory RGBA pixel bytes currently retained by this page descriptor.
    #[must_use]
    pub fn rgba_memory_bytes(&self) -> usize {
        self.rgba_buffer.as_ref().map_or(0, |b| b.pixels.len())
            + self
                .themed_rgba_buffer
                .as_ref()
                .map_or(0, |(_, _, b)| b.pixels.len())
            + self
                .crisp_band
                .as_ref()
                .map_or(0, RenderedPageBand::rgba_memory_bytes)
    }

    /// Returns `true` when this page is backed by a direct PNG file on disk (decoded directly by
    /// NSH's image loader with zero base64 overhead and GPU/worker CSS filter dark mode).
    #[must_use]
    pub fn is_file_png(&self) -> bool {
        self.svg_path.as_ref().is_some_and(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        })
    }

    /// Returns a globally unique per-document + per-page identity key so reactive `each(...)`
    /// lists never reuse image nodes or bundle pages across two simultaneously open `.typ` files.
    #[must_use]
    pub fn unique_page_key(&self) -> String {
        if let Some(path) = &self.svg_path {
            // Include the session's unique root directory (parent of `rev-N/`) so pages from
            // different Typst documents always receive distinct keys, while updates within the
            // SAME document keep stable page identity across `render_rev` edits!
            let session_dir = path
                .parent()
                .and_then(|rev_dir| {
                    let is_rev = rev_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("rev-"));
                    if is_rev {
                        rev_dir.parent()
                    } else {
                        Some(rev_dir)
                    }
                })
                .unwrap_or(path.as_path());
            format!("{}#{}", session_dir.display(), self.page_index)
        } else {
            format!("inline:{}:{}", self.page_index, self.png_bytes_len)
        }
    }

    /// Returns the direct NSH `image(...)` source string for this page.
    ///
    /// - For direct-disk PNG pages, returns the absolute file path (zero UI-thread I/O, zero
    ///   base64 RAM overhead; dark mode is applied via native NSH CSS `invert` + `hue-rotate`).
    /// - For disk SVG or inline pages, returns the appropriate `data:` URI.
    #[must_use]
    pub fn image_source_uri(&self, dark_mode: bool) -> String {
        if self.is_file_png()
            && let Some(path) = &self.svg_path
        {
            return path.to_string_lossy().into_owned();
        }
        self.load_display_data_uri(dark_mode)
    }

    /// Exact Typst page width in points (`pt`), falling back to `width_px`.
    #[must_use]
    pub fn width_pt(&self) -> f32 {
        if self.width_pt_x100 > 0 {
            self.width_pt_x100 as f32 / 100.0
        } else {
            self.width_px.max(1) as f32
        }
    }

    /// Exact Typst page height in points (`pt`), falling back to `height_px`.
    #[must_use]
    pub fn height_pt(&self) -> f32 {
        if self.height_pt_x100 > 0 {
            self.height_pt_x100 as f32 / 100.0
        } else {
            self.height_px.max(1) as f32
        }
    }

    /// Loads and encodes the crisp display `data:` URI for this page (on demand for disk-backed
    /// PNG/SVG pages, or from inline light/dark URIs for inline PNG pages).
    #[must_use]
    pub fn load_display_data_uri(&self, dark_mode: bool) -> String {
        if let Some(path) = &self.svg_path {
            if self.is_file_png() {
                if let Ok(png_bytes) = std::fs::read(path)
                    && !png_bytes.is_empty()
                {
                    let final_bytes = if dark_mode {
                        crate::dark_mode::invert_png_for_dark_mode(&png_bytes).unwrap_or(png_bytes)
                    } else {
                        png_bytes
                    };
                    let encoded = base64::engine::general_purpose::STANDARD.encode(&final_bytes);
                    return format!("data:image/png;base64,{encoded}");
                }
            } else if let Ok(svg_xml) = std::fs::read_to_string(path)
                && !svg_xml.is_empty()
            {
                let final_xml = if dark_mode {
                    crate::dark_mode::invert_svg_for_dark_mode(&svg_xml)
                } else {
                    svg_xml
                };
                let encoded =
                    base64::engine::general_purpose::STANDARD.encode(final_xml.as_bytes());
                return format!("data:image/svg+xml;base64,{encoded}");
            }
        }
        if dark_mode && !self.dark_data_uri.is_empty() {
            self.dark_data_uri.clone()
        } else {
            self.data_uri.clone()
        }
    }

    /// Lazily generates [`Self::dark_data_uri`] on demand from [`Self::data_uri`] if it was
    /// deferred during fast light-mode incremental compilation.
    pub fn ensure_dark_data_uri(&mut self) {
        if !self.dark_data_uri.is_empty() || self.svg_path.is_some() {
            return;
        }
        let Some(b64) = self.data_uri.strip_prefix("data:image/png;base64,") else {
            self.dark_data_uri = self.data_uri.clone();
            return;
        };
        if let Ok(png_bytes) = base64::engine::general_purpose::STANDARD.decode(b64)
            && let Some(dark_bytes) = crate::dark_mode::invert_png_for_dark_mode(&png_bytes)
        {
            let encoded_dark = base64::engine::general_purpose::STANDARD.encode(&dark_bytes);
            self.dark_data_uri = format!("data:image/png;base64,{encoded_dark}");
        } else {
            self.dark_data_uri = self.data_uri.clone();
        }
    }
}

/// Encodes raw rendered PNG bytes into a [`RenderedTypstPage`] with natural dimensions and
/// optional hue-preserving Smart Dark Mode inversion.
///
/// Skipping dark-mode PNG decode/re-encode when `include_dark` is `false` removes 80–250 ms/page
/// of CPU overhead from live incremental light-mode previews.
pub(crate) fn build_rendered_page_fast(
    page_index: usize,
    png_bytes: &[u8],
    include_dark: bool,
) -> RenderedTypstPage {
    let png_bytes_len = png_bytes.len();
    let (width_px, height_px) =
        crate::dark_mode::read_png_dimensions(png_bytes).unwrap_or((595, 842));
    let encoded_light = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    let data_uri = format!("data:image/png;base64,{encoded_light}");
    let dark_data_uri = if include_dark {
        match crate::dark_mode::invert_png_for_dark_mode(png_bytes) {
            Some(dark_bytes) => {
                let encoded_dark = base64::engine::general_purpose::STANDARD.encode(&dark_bytes);
                format!("data:image/png;base64,{encoded_dark}")
            }
            None => data_uri.clone(),
        }
    } else {
        String::new()
    };

    RenderedTypstPage {
        page_index,
        png_bytes_len,
        width_px,
        height_px,
        width_pt_x100: 0,
        height_pt_x100: 0,
        svg_path: None,
        render_rev: 0,
        data_uri,
        dark_data_uri,
        rgba_buffer: None,
        themed_rgba_buffer: None,
        crisp_band: None,
    }
}

/// Encodes raw rendered PNG bytes into a [`RenderedTypstPage`] with natural dimensions and
/// hue-preserving Smart Dark Mode fallback.
pub(crate) fn build_rendered_page(page_index: usize, png_bytes: &[u8]) -> RenderedTypstPage {
    build_rendered_page_fast(page_index, png_bytes, true)
}

/// Result of compiling Typst source text into live rendered PNG preview pages.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypstPreviewResult {
    /// Rendered preview pages in document order (empty if compilation failed).
    pub pages: Vec<RenderedTypstPage>,
    /// Diagnostics parsed from `typst` CLI stderr output.
    pub diagnostics: Vec<TypstDiagnostic>,
    /// End-to-end compilation wall time in milliseconds.
    pub compile_time_ms: u64,
    /// Path to the `typst` executable that was invoked.
    pub binary_used: PathBuf,
    /// Captured stderr summary when `typst` exited with a non-zero status code.
    pub error_summary: Option<String>,
}

/// RAII guard that removes a temporary preview compilation directory on drop.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Compiles `source` using `typst_binary` into rendered PNG preview pages encoded as data URIs.
///
/// Clamps `ppi` to `72..=300`, honors Air-Gapped Offline Mode via `TYPST_OFFLINE=1`, parses
/// compiler stderr into structured [`TypstDiagnostic`] entries, and always cleans up its
/// temporary directory before returning.
///
/// Compilation failures (non-zero exit code) return `Ok(TypstPreviewResult)` with empty `pages`,
/// populated `diagnostics`, and `error_summary = Some(...)` so the UI can present rich errors
/// without crashing.
pub fn compile_typst_preview_pages(
    typst_binary: &Path,
    source: &str,
    working_dir: Option<&Path>,
    ppi: u32,
    net_gate: &NetGate,
) -> Result<TypstPreviewResult, BackendError> {
    static PREVIEW_COUNTER: AtomicU64 = AtomicU64::new(0);

    let clamped_ppi = ppi.clamp(72, 300);
    let binary_label = typst_binary.to_string_lossy().into_owned();

    let seq = PREVIEW_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "ecclesia_typst_preview_{}_{}",
        std::process::id(),
        seq
    ));
    std::fs::create_dir_all(&tmp_dir).map_err(|io_err| BackendError::ProcessSpawn {
        binary: binary_label.clone(),
        source: io_err,
    })?;
    let _cleanup_guard = TempDirGuard(tmp_dir.clone());

    let output_template = tmp_dir.join("page-{p}.png");
    let active_dir = working_dir.filter(|dir| dir.is_dir());

    let mut cmd = Command::new(typst_binary);
    cmd.arg("compile");

    if let Some(dir) = active_dir {
        // Feed source over stdin with `--root <dir>` and `current_dir(dir)` so relative
        // `#include`, `#import "./..."`, `#image(...)`, and `#bibliography(...)` resolve
        // naturally inside multi-file Typst projects.
        cmd.arg("-")
            .arg(&output_template)
            .arg("--format")
            .arg("png")
            .arg("--ppi")
            .arg(clamped_ppi.to_string())
            .arg("--root")
            .arg(dir)
            .arg("--font-path")
            .arg(dir)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    } else {
        let input_path = tmp_dir.join("preview.typ");
        std::fs::write(&input_path, source).map_err(|io_err| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source: io_err,
        })?;
        cmd.arg("--format")
            .arg("png")
            .arg("--ppi")
            .arg(clamped_ppi.to_string())
            .arg(&input_path)
            .arg(&output_template)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    }

    configure_background_command(&mut cmd);

    if net_gate.mode() == NetworkMode::Offline {
        apply_offline_env(&mut cmd);
        log::debug!("running `{binary_label}` live preview in Air-Gapped Offline Mode");
    }

    let started = Instant::now();
    let output = if active_dir.is_some() {
        let mut child = cmd.spawn().map_err(|io_err| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source: io_err,
        })?;
        let stdin_handle = child.stdin.take();
        let source_bytes = source.as_bytes();
        let wait_res = std::thread::scope(|scope| {
            if let Some(mut stdin) = stdin_handle {
                scope.spawn(move || {
                    use std::io::Write as _;
                    let _ = stdin.write_all(source_bytes);
                });
            }
            child.wait_with_output()
        });
        wait_res.map_err(|io_err| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source: io_err,
        })?
    } else {
        cmd.output().map_err(|io_err| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source: io_err,
        })?
    };
    let compile_time_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let diagnostics = parse_cli_diagnostics(&stderr);

    if !output.status.success() {
        let error_summary = if stderr.trim().is_empty() {
            Some(format!(
                "`{binary_label}` exited with status {:?}",
                output.status.code()
            ))
        } else {
            Some(stderr)
        };
        return Ok(TypstPreviewResult {
            pages: Vec::new(),
            diagnostics,
            compile_time_ms,
            binary_used: typst_binary.to_path_buf(),
            error_summary,
        });
    }

    let mut rendered_files: Vec<(usize, PathBuf)> = Vec::new();
    let entries = std::fs::read_dir(&tmp_dir).map_err(|io_err| BackendError::ProcessSpawn {
        binary: binary_label.clone(),
        source: io_err,
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && let Some(rest) = name.strip_prefix("page-")
            && let Some(num_str) = rest.strip_suffix(".png")
            && let Ok(page_num) = num_str.parse::<usize>()
        {
            rendered_files.push((page_num, path));
        }
    }
    rendered_files.sort_by_key(|(page_num, _)| *page_num);
    if rendered_files.is_empty() && output_template.is_file() {
        rendered_files.push((1, output_template));
    }

    let mut pages = Vec::with_capacity(rendered_files.len());
    for (page_index, (_page_num, png_path)) in rendered_files.into_iter().enumerate() {
        let bytes = std::fs::read(&png_path).map_err(|io_err| BackendError::ProcessSpawn {
            binary: binary_label.clone(),
            source: io_err,
        })?;
        pages.push(build_rendered_page(page_index, &bytes));
    }

    Ok(TypstPreviewResult {
        pages,
        diagnostics,
        compile_time_ms,
        binary_used: typst_binary.to_path_buf(),
        error_summary: None,
    })
}

/// Managed background `tinymist lsp` process that terminates cleanly on drop.
#[derive(Debug)]
pub struct TinymistBackgroundProcess {
    binary: PathBuf,
    pid: u32,
    child: Option<Child>,
}

impl TinymistBackgroundProcess {
    /// Spawns `<binary> lsp` in the background with piped stdin, null stdout/stderr (to prevent
    /// OS pipe buffer deadlocks), and no console window on Windows.
    ///
    /// Honors Air-Gapped Offline Mode by setting `TYPST_OFFLINE=1` and unroutable proxy variables
    /// when `net_gate` is offline.
    pub fn start(binary: &Path, net_gate: &NetGate) -> Result<Self, BackendError> {
        let mut cmd = Command::new(binary);
        cmd.arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_background_command(&mut cmd);

        if net_gate.mode() == NetworkMode::Offline {
            apply_offline_env(&mut cmd);
            log::debug!(
                "starting `{}` lsp in Air-Gapped Offline Mode",
                binary.display()
            );
        }

        let child = cmd.spawn().map_err(|source| BackendError::ProcessSpawn {
            binary: binary.to_string_lossy().into_owned(),
            source,
        })?;
        let pid = child.id();

        Ok(Self {
            binary: binary.to_path_buf(),
            pid,
            child: Some(child),
        })
    }

    /// Returns `true` if the background `tinymist` child process is still alive.
    #[must_use]
    pub fn is_running(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                self.child = None;
                false
            }
        }
    }

    /// Returns the OS process ID of the spawned `tinymist` process.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Returns the executable path used to start this `tinymist` process.
    #[must_use]
    pub fn binary_path(&self) -> &Path {
        &self.binary
    }

    /// Kills and reaps the background `tinymist` process if it is still running.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for TinymistBackgroundProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_typst_cli_stderr_diagnostics_with_spans_and_hints() {
        let stderr = r#"
error: unknown variable: foo
  ┌─ chapters/intro.typ:12:5
  │
12│ #foo
  │  ^^^
hint: did you mean `for`?

warning: unused label
  ┌─ main.typ:3:1
"#;
        let diags = parse_cli_diagnostics(stderr);
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diags[0].message, "unknown variable: foo");
        assert_eq!(diags[0].hints, vec!["did you mean `for`?"]);
        let span = diags[0].span.as_ref().unwrap();
        assert_eq!(span.file, PathBuf::from("chapters/intro.typ"));
        assert_eq!(span.line, 12);
        assert_eq!(span.col, 5);

        assert_eq!(diags[1].severity, DiagnosticSeverity::Warning);
    }

    #[test]
    fn computes_document_metrics_offline() {
        let src = "= Title <sec:title>\nHello world @sec:title.\n== Details\nMore text here.";
        let metrics = compute_typst_document_metrics(src, 3);
        assert_eq!(metrics.page_count, 3);
        assert_eq!(metrics.heading_count, 2);
        assert_eq!(metrics.label_count, 1);
        assert_eq!(metrics.reference_count, 1);
        assert!(metrics.word_count >= 7);
    }

    #[test]
    fn normalizes_user_binary_paths_and_rejects_empty() {
        assert_eq!(
            normalize_user_binary_path(r#"  "C:\Program Files\typst\typst.exe"  "#),
            Some(PathBuf::from(r"C:\Program Files\typst\typst.exe"))
        );
        assert_eq!(
            normalize_user_binary_path("  '/usr/local/bin/tinymist'  "),
            Some(PathBuf::from("/usr/local/bin/tinymist"))
        );
        assert_eq!(
            normalize_user_binary_path("  /opt/homebrew/bin/typst\n"),
            Some(PathBuf::from("/opt/homebrew/bin/typst"))
        );
        assert_eq!(normalize_user_binary_path(""), None);
        assert_eq!(normalize_user_binary_path("   \t\r\n "), None);
        assert_eq!(normalize_user_binary_path(r#""""#), None);
        assert_eq!(normalize_user_binary_path("''"), None);
        assert_eq!(normalize_user_binary_path(r#""   ""#), None);
    }

    #[test]
    fn detects_typst_and_tinymist_with_bogus_override_vs_auto_detect() {
        assert!(detect_typst_binary(Some(r"C:\ecclesia_nonexistent_dir\typst.exe")).is_none());
        assert!(detect_tinymist_binary(Some("/ecclesia_nonexistent_dir/tinymist")).is_none());

        let auto_typst = detect_typst_binary(None);
        assert_eq!(detect_typst_binary(Some("   ")), auto_typst);
        if let Some(tool) = auto_typst {
            assert!(tool.path.is_file());
            assert!(matches!(
                tool.source,
                ToolSource::SystemPath | ToolSource::KnownInstallDir
            ));

            let quoted = format!("\"{}\"", tool.path.display());
            let overridden = detect_typst_binary(Some(&quoted)).unwrap();
            assert_eq!(overridden.path, tool.path);
            assert_eq!(overridden.source, ToolSource::UserSetting);
        }

        let auto_tinymist = detect_tinymist_binary(None);
        assert_eq!(detect_tinymist_binary(Some("   ")), auto_tinymist);
        if let Some(tool) = auto_tinymist {
            assert!(tool.path.is_file());
            assert!(matches!(
                tool.source,
                ToolSource::SystemPath | ToolSource::KnownInstallDir
            ));

            let quoted = format!("\"{}\"", tool.path.display());
            let overridden = detect_tinymist_binary(Some(&quoted)).unwrap();
            assert_eq!(overridden.path, tool.path);
            assert_eq!(overridden.source, ToolSource::UserSetting);
        }
    }

    #[test]
    fn compiles_typst_preview_pages_and_reports_syntax_errors() {
        let Some(typst) = detect_typst_binary(None) else {
            return;
        };
        let gate = NetGate::new(NetworkMode::Offline);

        let preview =
            compile_typst_preview_pages(&typst.path, "= Hello\n$ x^2 + 1 $", None, 144, &gate)
                .unwrap();
        assert!(preview.error_summary.is_none());
        assert_eq!(preview.binary_used, typst.path);
        assert_eq!(preview.pages.len(), 1);
        assert_eq!(preview.pages[0].page_index, 0);
        assert!(preview.pages[0].width_px > 0);
        assert!(preview.pages[0].height_px > 0);
        assert!(
            preview.pages[0]
                .data_uri
                .starts_with("data:image/png;base64,")
        );
        assert!(
            preview.pages[0]
                .dark_data_uri
                .starts_with("data:image/png;base64,")
        );
        assert_ne!(preview.pages[0].data_uri, preview.pages[0].dark_data_uri);
        assert!(preview.pages[0].png_bytes_len > 100);

        let invalid = compile_typst_preview_pages(
            &typst.path,
            "= Broken\n#nonexistent_ecclesia_fn(1, 2",
            None,
            144,
            &gate,
        )
        .unwrap();
        assert!(invalid.pages.is_empty());
        assert!(invalid.error_summary.is_some());
        assert!(
            invalid
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Error)
        );
    }

    #[test]
    fn tinymist_background_process_handles_missing_binary_and_clean_lifecycle() {
        let gate = NetGate::new(NetworkMode::Offline);
        let missing = TinymistBackgroundProcess::start(
            Path::new("/ecclesia_nonexistent_dir/tinymist"),
            &gate,
        );
        assert!(matches!(missing, Err(BackendError::ProcessSpawn { .. })));

        if let Some(tinymist) = detect_tinymist_binary(None) {
            let mut proc = TinymistBackgroundProcess::start(&tinymist.path, &gate).unwrap();
            assert!(proc.pid() > 0);
            assert_eq!(proc.binary_path(), tinymist.path.as_path());
            assert!(proc.is_running());
            proc.stop();
            assert!(!proc.is_running());
        }
    }

    #[test]
    fn offline_env_sets_typst_offline_and_unroutable_proxies() {
        let mut cmd = Command::new("typst");
        apply_offline_env(&mut cmd);
        let envs: std::collections::BTreeMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();

        let lookup = |name: &str| -> Option<&str> {
            envs.iter()
                .find(|(k, _)| {
                    if cfg!(windows) {
                        k.eq_ignore_ascii_case(name)
                    } else {
                        k.as_str() == name
                    }
                })
                .and_then(|(_, v)| v.as_deref())
        };

        assert_eq!(lookup("TYPST_OFFLINE"), Some("1"));
        for proxy_var in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            assert_eq!(
                lookup(proxy_var),
                Some("http://127.0.0.1:0"),
                "expected `{proxy_var}` to point to unroutable loopback proxy"
            );
        }
        assert_eq!(lookup("NO_PROXY"), Some(""));
        assert_eq!(lookup("no_proxy"), Some(""));
    }

    #[test]
    fn compiles_multifile_preview_with_working_dir_stdin_and_include() {
        let Some(typst) = detect_typst_binary(None) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_typst_multifile_preview_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _guard = TempDirGuard(dir.clone());
        std::fs::write(
            dir.join("chapter.typ"),
            "== Included Chapter\nHello from child.",
        )
        .unwrap();

        let gate = NetGate::new(NetworkMode::Offline);
        let preview = compile_typst_preview_pages(
            &typst.path,
            "= Main\n#include \"chapter.typ\"",
            Some(&dir),
            96,
            &gate,
        )
        .unwrap();
        assert!(preview.error_summary.is_none());
        assert_eq!(preview.pages.len(), 1);
    }

    #[test]
    fn lists_available_typst_fonts_sorted_and_deduplicated() {
        assert!(
            list_available_typst_fonts(Path::new("/ecclesia_nonexistent_dir/typst"), None)
                .is_empty()
        );

        let Some(typst) = detect_typst_binary(None) else {
            return;
        };
        let fonts = list_available_typst_fonts(&typst.path, None);
        assert!(
            !fonts.is_empty(),
            "expected Typst to report at least one bundled or system font"
        );
        for pair in fonts.windows(2) {
            assert!(
                pair[0] < pair[1],
                "expected strictly sorted deduplicated fonts, saw {:?} before {:?}",
                pair[0],
                pair[1]
            );
        }
    }
}
