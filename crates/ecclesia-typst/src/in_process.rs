//! Native in-process Typst 0.15.1 compiler, rasterizer, HTML exporter, and `typst-ide` intelligence
//! engine (zero external `typst.exe` or `tinymist.exe` subprocesses required).
//!
//! Capabilities:
//! - [`EcclesiaTypstWorld`]: Shared-font (`typst-kit` embedded + system + workspace fonts),
//!   live-buffer-aware [`typst::World`] and [`typst_ide::IdeWorld`] supporting both `PagedDocument`
//!   and `HtmlDocument` compilation, plus offline local `@preview`/`@local` package resolution.
//! - [`InProcessTypstSession`]: Per-document cached `Arc<PagedDocument>` session unlocking:
//!   - Sub-frame-budget incremental recompilation with exact [`TypstDiagnostic`] reporting,
//!   - Direct [`PreviewLinkHotspot`] extraction (`#link("https://...")`, `#link(<label>)`, TOC/refs),
//!   - Direct [`PageTextLayer`] extraction from `FrameItem::Text` (zero PDF round-trip),
//!   - Zoom-exact on-demand page rasterization (`render_page_at_scale`) crisp at `300%+` zoom,
//!   - Live HTML export preview (`compile_html`) with native Markdown projection + raw HTML,
//!   - Offline `typst-ide` hover tooltips with live evaluated expression values, completions,
//!     go-to-definition, and bidirectional `jump_from_click` / `jump_from_cursor` SyncTeX.
//! - [`InProcessTypstBackend`]: Clean [`TypstCompilerBackend`] implementation exporting PDF, PNG,
//!   SVG, and HTML completely in-process.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use typst::diag::{FileError, FileResult, Severity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration, Func, Value};
use typst::introspection::PagedPosition;
use typst::layout::{Abs, Frame, FrameItem, Point, Sides, Size, Transform};
use typst::model::Destination;
use typst::syntax::ast::{self, AstNode as _};
use typst::syntax::package::PackageSpec as TypstPackageSpec;
use typst::syntax::{
    DiagSpan, FileId, LinkedNode, RootedPath, Side, Source, SyntaxKind, VirtualPath, VirtualRoot,
};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Feature, Library, LibraryExt as _, World, WorldExt as _};
use typst_html::{HtmlDocument, HtmlElement, HtmlNode, HtmlOptions};
use typst_ide::{CompletionKind, Definition, IdeWorld, Jump, Tooltip};
use typst_kit::datetime::Time;
use typst_kit::fonts::{self as kit_fonts, FontStore};
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, PdfStandard as TypstPdfStandard, PdfStandards};
use typst_render::RenderOptions;
use typst_svg::SvgOptions;

use crate::backend::{
    BackendError, CompileOutput, CompiledPageMeta, DiagnosticSeverity, RenderedPageBand,
    RenderedTypstPage, RgbaPageBuffer, TypstCompilerBackend, TypstDiagnostic,
};
use crate::completions::{
    build_rich_typst_hover_markdown, extract_tidy_doc_comment, lookup_typst_doc,
};
use crate::config::TinymistConfig;
use crate::dark_mode::{
    PreviewBackgroundTheme, recolor_rgba_for_theme, themed_rgba_content_hash,
    unpremultiply_tiny_skia_rgba_in_place,
};
use crate::docs_reflect::{
    format_func_hover_markdown, format_module_hover_markdown, format_param_hover_markdown,
    format_param_value_hover_markdown, format_symbol_hover_markdown, format_type_hover_markdown,
    lookup_typst_doc_target,
};
use crate::export::{ExportFormat, PdfStandard};
use crate::lsp_client::{LspCompletionItem, LspHoverInfo, LspLocation, TinymistLspClient};
use crate::pdf_text::{PageTextLayer, TextRun};
use crate::preview_sync::{PageRect, PreviewSpatialIndex, SourceSpan};
use crate::snippets::{TypstCursorContext, detect_typst_context};
use crate::synctex::{EditorJumpTarget, PreviewJumpTarget};

/// Default preview rasterization scale (`144 PPI = 2.0 px/pt`, sharp at 100%–130% zoom).
pub const DEFAULT_PREVIEW_PIXEL_PER_PT: f32 = 2.0;

/// Minimum allowed zoom-exact rasterization scale (`72 PPI = 1.0 px/pt`).
pub const MIN_RENDER_PIXEL_PER_PT: f32 = 1.0;

/// Maximum allowed zoom-exact rasterization scale (`432 PPI = 6.0 px/pt`, razor sharp at 300%+).
pub const MAX_RENDER_PIXEL_PER_PT: f32 = 6.0;

/// Strict per-session LRU RGBA pixel memory budget (`28 MiB`). Off-screen pages beyond this
/// budget release their resident `RgbaPageBuffer` while retaining lightweight `PageTextLayer`,
/// `PreviewLinkHotspot`, and exact Typst point dimensions for instant lazy re-rasterization.
pub const MAX_CACHED_RGBA_BYTES: usize = 28 * 1024 * 1024;

/// Maximum number of pages rasterized eagerly during initial compilation before returning.
/// Remaining pages are returned as exact-dimension lazy placeholders and rasterized on demand
/// as the user scrolls, keeping 100+ page theses sub-second instead of blocking for 15–60s.
pub const INITIAL_EAGER_PAGES: usize = 4;

/// Dedicated compiler thread stack size (`8 MiB`) matching `typst-cli` so deeply nested templates
/// and `@preview` packages (CeTZ, Fletcher, Codly, CTheorems) never overflow Windows' 1–2 MiB
/// default worker stack.
const TYPST_COMPILE_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Process-wide lazily initialized Typst font store (embedded + system fonts loaded once).
pub(crate) fn shared_font_store() -> &'static Arc<FontStore> {
    static STORE: OnceLock<Arc<FontStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut store = FontStore::new();
        store.extend(kit_fonts::embedded());
        store.extend(kit_fonts::system());
        Arc::new(store)
    })
}

/// Process-wide lazily initialized Typst standard library with HTML + A11y features enabled.
pub(crate) fn shared_library() -> &'static Arc<LazyHash<Library>> {
    static LIB: OnceLock<Arc<LazyHash<Library>>> = OnceLock::new();
    LIB.get_or_init(|| {
        let features = [Feature::Html, Feature::A11yExtras].into_iter().collect();
        let lib = Library::builder().with_features(features).build();
        Arc::new(LazyHash::new(lib))
    })
}

/// Returns the deduplicated, sorted list of font family names available to the in-process engine.
#[must_use]
pub fn list_in_process_typst_fonts() -> Vec<String> {
    let store = shared_font_store();
    let mut families: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (family, _) in store.book().families() {
        families.insert(family.to_owned());
    }
    families.into_iter().collect()
}

/// Destination of a clickable link hotspot extracted directly from a compiled [`PagedDocument`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PreviewLinkTarget {
    /// External URL (`https://...`, `mailto:...`, etc.).
    ExternalUrl(String),
    /// Internal document jump (`#link(<label>)`, `#ref`, table of contents, footnotes).
    InternalPage {
        /// 0-based target page index.
        page_index: usize,
        /// Target X coordinate in Typst points (`pt`).
        x_pt: f32,
        /// Target Y coordinate in Typst points (`pt`).
        y_pt: f32,
    },
}

/// A clickable link region on a compiled Typst preview page in Typst points (`pt`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewLinkHotspot {
    /// 0-based page index where this link appears.
    pub page_index: usize,
    /// Left edge in Typst points (`pt`) from page top-left.
    pub x_pt: f32,
    /// Top edge in Typst points (`pt`) from page top-left.
    pub y_pt: f32,
    /// Width in Typst points (`pt`).
    pub w_pt: f32,
    /// Height in Typst points (`pt`).
    pub h_pt: f32,
    /// Destination when the user clicks this link.
    pub target: PreviewLinkTarget,
    /// Human-readable hover label (URL or `"Page N"`).
    pub label: String,
}

/// Result of clicking a point on a rendered preview page resolved via `typst-ide`.
#[derive(Debug, Clone, PartialEq)]
pub enum InProcessJump {
    /// Jump to an external URL link clicked on the page.
    ExternalUrl(String),
    /// Jump to an internal page location (`#link(<label>)` / TOC / footnote).
    InternalPage(PreviewJumpTarget),
    /// Exact SyncTeX jump back to a source file & 0-based `(line, utf16_col)`.
    SourceLocation(EditorJumpTarget),
}

/// Complete output of one in-process `PagedDocument` compilation pass.
#[derive(Debug, Clone)]
pub struct InProcessCompileOutput {
    /// Rendered page descriptors backed by direct disk PNGs (`rev-{N}/page-{p}.png`).
    pub pages: Vec<RenderedTypstPage>,
    /// Extracted clickable internal & external link hotspots across all pages.
    pub links: Vec<PreviewLinkHotspot>,
    /// Native per-page text runs extracted directly from Typst layout frames (zero PDF round-trip).
    pub text_layers: Vec<PageTextLayer>,
    /// Structured compiler errors and warnings with 1-based line/column spans.
    pub diagnostics: Vec<TypstDiagnostic>,
    /// End-to-end compilation + initial render duration in milliseconds.
    pub compile_time_ms: u64,
    /// Monotonic compile revision number.
    pub render_rev: u64,
    /// `true` when compilation succeeded with zero fatal errors.
    pub succeeded: bool,
}

/// Complete output of one in-process `HtmlDocument` compilation pass for live HTML preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InProcessHtmlOutput {
    /// Pretty-formatted raw HTML5 string produced by `typst_html::html`.
    pub html_source: String,
    /// Clean structured Markdown projection of the HTML DOM for native NSH `TextView` rendering.
    pub preview_markdown: String,
    /// Non-fatal compiler warnings emitted during HTML compilation.
    pub warnings: Vec<TypstDiagnostic>,
    /// End-to-end HTML compilation duration in milliseconds.
    pub compile_time_ms: u64,
}

/// Cached per-file slot inside [`EcclesiaTypstWorld`].
#[derive(Debug, Clone, Default)]
struct FileSlot {
    source: Option<FileResult<Source>>,
    bytes: Option<FileResult<Bytes>>,
}

/// Live-buffer-aware [`typst::World`] and [`typst_ide::IdeWorld`] for in-process compilation.
pub struct EcclesiaTypstWorld {
    root: PathBuf,
    main_id: FileId,
    main_disk_path: PathBuf,
    library: Arc<LazyHash<Library>>,
    fonts: Arc<FontStore>,
    time: Time,
    slots: Mutex<HashMap<FileId, FileSlot>>,
    overlay_sources: HashMap<FileId, Source>,
    package_roots: Vec<PathBuf>,
}

impl EcclesiaTypstWorld {
    /// Creates a new in-process Typst world rooted at `root`, compiling `entry_file` with
    /// `live_source` overlaid in memory (never requiring the file to be saved to disk first).
    #[must_use]
    pub fn new(root: &Path, entry_file: &Path, live_source: &str) -> Self {
        let canonical_root = canonicalize_soft(root);
        let canonical_entry = canonicalize_soft(entry_file);

        let (effective_root, rel_vpath) = match canonical_entry.strip_prefix(&canonical_root) {
            Ok(rel) if !rel.as_os_str().is_empty() => (canonical_root, rel.to_path_buf()),
            _ => {
                let parent = canonical_entry
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| canonical_root.clone());
                let fname = canonical_entry
                    .file_name()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("main.typ"));
                (parent, fname)
            }
        };

        let rel_str = rel_vpath.to_string_lossy().replace('\\', "/");
        let vpath = VirtualPath::new(&rel_str)
            .unwrap_or_else(|_| VirtualPath::new("main.typ").expect("valid fallback vpath"));
        let main_id = FileId::new(RootedPath::new(VirtualRoot::Project, vpath));
        let main_source = Source::new(main_id, live_source.to_owned());
        let mut overlay_sources = HashMap::new();
        overlay_sources.insert(main_id, main_source);

        Self {
            root: effective_root,
            main_id,
            main_disk_path: canonical_entry,
            library: Arc::clone(shared_library()),
            fonts: Arc::clone(shared_font_store()),
            time: Time::system(),
            slots: Mutex::new(HashMap::new()),
            overlay_sources,
            package_roots: discover_local_package_roots(),
        }
    }

    /// Returns the main entry [`FileId`].
    #[must_use]
    pub const fn main_id(&self) -> FileId {
        self.main_id
    }

    /// Incrementally updates the live main [`Source`] buffer in place using Typst's
    /// [`Source::replace`], preserving `comemo` incremental parse/layout caches and hot
    /// `@preview`/`@local` package file slots while invalidating project-local disk slots so
    /// edits to sibling `.typ` files are picked up immediately.
    pub fn update_main_source(&mut self, live_source: &str) {
        if let Some(src) = self.overlay_sources.get_mut(&self.main_id) {
            if src.text() != live_source {
                src.replace(live_source);
            }
        } else {
            self.overlay_sources.insert(
                self.main_id,
                Source::new(self.main_id, live_source.to_owned()),
            );
        }
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|id, _| matches!(id.root(), VirtualRoot::Package(_)));
        }
    }

    /// Returns whether this world targets the same canonical workspace root and main entry file.
    #[must_use]
    pub fn matches_target(&self, root: &Path, entry_file: &Path) -> bool {
        let canonical_entry = canonicalize_soft(entry_file);
        if self.main_disk_path != canonical_entry {
            return false;
        }
        let canonical_root = canonicalize_soft(root);
        match canonical_entry.strip_prefix(&canonical_root) {
            Ok(rel) if !rel.as_os_str().is_empty() => self.root == canonical_root,
            _ => canonical_entry.parent().is_some_and(|p| self.root == p),
        }
    }

    /// Returns the live main [`Source`] buffer.
    #[must_use]
    pub fn main_source(&self) -> Source {
        self.overlay_sources
            .get(&self.main_id)
            .cloned()
            .unwrap_or_else(|| Source::new(self.main_id, String::new()))
    }

    /// Resolves a Typst [`FileId`] back to an on-disk path (for diagnostics, definitions, SyncTeX).
    #[must_use]
    pub fn resolve_file_id_path(&self, id: FileId) -> Option<PathBuf> {
        if id == self.main_id {
            return Some(self.main_disk_path.clone());
        }
        match id.root() {
            VirtualRoot::Package(pkg) => {
                resolve_local_package_file(&self.package_roots, pkg, id.vpath())
            }
            VirtualRoot::Project => id.vpath().realize(&self.root).ok(),
        }
    }

    fn resolve_path(&self, id: FileId) -> FileResult<PathBuf> {
        match id.root() {
            VirtualRoot::Package(pkg) => {
                resolve_local_package_file(&self.package_roots, pkg, id.vpath())
                    .ok_or_else(|| FileError::NotFound(PathBuf::from(format!("{pkg}"))))
            }
            VirtualRoot::Project => id
                .vpath()
                .realize(&self.root)
                .map_err(|_| FileError::AccessDenied),
        }
    }
}

impl World for EcclesiaTypstWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if let Some(src) = self.overlay_sources.get(&id) {
            return Ok(src.clone());
        }
        if let Ok(slots) = self.slots.lock()
            && let Some(Some(cached)) = slots.get(&id).map(|s| &s.source)
        {
            return cached.clone();
        }

        let path = self.resolve_path(id)?;
        let res = read_file_bytes(&path).and_then(|bytes| {
            let text = std::str::from_utf8(&bytes).map_err(|_| FileError::InvalidUtf8)?;
            Ok(Source::new(id, text.to_owned()))
        });

        if let Ok(mut slots) = self.slots.lock() {
            slots.entry(id).or_default().source = Some(res.clone());
        }
        res
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if let Some(src) = self.overlay_sources.get(&id) {
            return Ok(Bytes::from_string(src.text().to_owned()));
        }
        if let Ok(slots) = self.slots.lock()
            && let Some(Some(cached)) = slots.get(&id).map(|s| &s.bytes)
        {
            return cached.clone();
        }

        let path = self.resolve_path(id)?;
        let res = read_file_bytes(&path).map(Bytes::new);

        if let Ok(mut slots) = self.slots.lock() {
            slots.entry(id).or_default().bytes = Some(res.clone());
        }
        res
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        self.time.today(offset)
    }
}

impl IdeWorld for EcclesiaTypstWorld {
    fn upcast(&self) -> &dyn World {
        self
    }

    fn files(&self) -> Vec<FileId> {
        let mut out = vec![self.main_id];
        if let Ok(slots) = self.slots.lock() {
            for &id in slots.keys() {
                if id != self.main_id {
                    out.push(id);
                }
            }
        }
        out
    }
}

/// Content-hashed per-page render cache entry reused across incremental edits whenever a page's
/// compiled Typst [`Frame`] and target scale bucket did not change.
#[derive(Clone)]
struct CachedPageEntry {
    frame_hash: u128,
    scale_bucket: u32,
    dark_mode: bool,
    last_used_seq: u64,
    page: RenderedTypstPage,
    text_layer: PageTextLayer,
    links: Vec<PreviewLinkHotspot>,
}

/// Cached compiled snapshot held inside [`InProcessTypstSession`] for instant zoom-exact
/// rasterization, incremental unchanged-page reuse, link lookup, and offline `typst-ide` queries.
struct CachedSessionState {
    world: Option<EcclesiaTypstWorld>,
    document: Option<Arc<PagedDocument>>,
    render_rev: u64,
    last_scale_bucket: u32,
    access_seq: u64,
    page_cache: HashMap<usize, CachedPageEntry>,
}

impl CachedSessionState {
    fn next_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.saturating_add(1);
        self.access_seq
    }

    fn total_rgba_bytes(&self) -> usize {
        self.page_cache
            .values()
            .map(|e| e.page.rgba_memory_bytes())
            .sum()
    }

    /// Enforces [`MAX_CACHED_RGBA_BYTES`] by evicting resident RGBA pixel buffers from the
    /// least-recently-used pages outside `protected_pages` while preserving lightweight text
    /// layers, links, and exact point dimensions.
    fn evict_rgba_over_budget(&mut self, protected_pages: &[usize]) {
        let mut total = self.total_rgba_bytes();
        if total <= MAX_CACHED_RGBA_BYTES {
            return;
        }
        let mut candidates: Vec<(u64, usize, usize)> = self
            .page_cache
            .iter()
            .filter_map(|(&idx, entry)| {
                let bytes = entry.page.rgba_memory_bytes();
                if bytes > 0 && !protected_pages.contains(&idx) {
                    Some((entry.last_used_seq, idx, bytes))
                } else {
                    None
                }
            })
            .collect();
        candidates.sort_by_key(|&(seq, idx, _)| (seq, idx));
        for (_, idx, bytes) in candidates {
            if total <= MAX_CACHED_RGBA_BYTES {
                break;
            }
            if let Some(entry) = self.page_cache.get_mut(&idx) {
                entry.page.evict_rgba_buffers();
                total = total.saturating_sub(bytes);
            }
        }
    }
}

/// Per-document stateful in-process Typst engine session.
///
/// Compiles `.typ` sources with zero subprocesses, rasterizes visible pages directly into
/// in-memory straight-RGBA8 buffers (`RgbaPageBuffer`, zero PNG encoding and zero temp files on
/// disk), retains `Arc<PagedDocument>` in RAM for zoom-exact on-demand rasterization (`300%+`
/// crisp rendering without recompiling), and serves sub-millisecond `typst-ide` hover tooltips,
/// SyncTeX jumps, completions, and live HTML previews.
pub struct InProcessTypstSession {
    compile_lock: Mutex<()>,
    state: Mutex<CachedSessionState>,
}

impl InProcessTypstSession {
    /// Creates a new isolated zero-disk in-process Typst session.
    #[must_use]
    pub fn new() -> Self {
        Self {
            compile_lock: Mutex::new(()),
            state: Mutex::new(CachedSessionState {
                world: None,
                document: None,
                render_rev: 0,
                last_scale_bucket: 200,
                access_seq: 0,
                page_cache: HashMap::new(),
            }),
        }
    }

    /// Compiles `live_source` for `entry_file` inside `workspace_root` completely in-process,
    /// rasterizes initial preview pages around page 0 at `pixel_per_pt` (clamped to `1.0..=6.0`),
    /// and extracts clickable links + native page text layers in one pass.
    #[must_use]
    pub fn compile_paged(
        &self,
        workspace_root: &Path,
        entry_file: &Path,
        live_source: &str,
        pixel_per_pt: f32,
        dark_mode: bool,
    ) -> InProcessCompileOutput {
        self.compile_paged_with_priority(
            workspace_root,
            entry_file,
            live_source,
            pixel_per_pt,
            dark_mode,
            0,
        )
    }

    /// Compiles `live_source` for `entry_file` inside `workspace_root` on an 8 MiB stack,
    /// eagerly rasterizes up to [`INITIAL_EAGER_PAGES`] centered around `priority_page` using
    /// fast PNG encoding, and emits exact-dimension lazy placeholders for off-screen pages so
    /// even 150+ page documents display immediately (`< 400 ms`) and render more pages on scroll.
    #[must_use]
    pub fn compile_paged_with_priority(
        &self,
        workspace_root: &Path,
        entry_file: &Path,
        live_source: &str,
        pixel_per_pt: f32,
        dark_mode: bool,
        priority_page: usize,
    ) -> InProcessCompileOutput {
        self.compile_paged_with_options(
            workspace_root,
            entry_file,
            live_source,
            pixel_per_pt,
            dark_mode,
            priority_page,
            INITIAL_EAGER_PAGES,
        )
    }

    /// Compiles `live_source` in-process with an explicit `max_eager_pages` budget (e.g. `2`
    /// during live typing for sub-15 ms visual updates, or [`INITIAL_EAGER_PAGES`] on open).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn compile_paged_with_options(
        &self,
        workspace_root: &Path,
        entry_file: &Path,
        live_source: &str,
        pixel_per_pt: f32,
        dark_mode: bool,
        priority_page: usize,
        max_eager_pages: usize,
    ) -> InProcessCompileOutput {
        let _compile_guard = self
            .compile_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let started = Instant::now();
        let scale = sanitize_pixel_per_pt(pixel_per_pt);
        let scale_bucket = (scale * 100.0).round() as u32;

        // Reuse the warm `EcclesiaTypstWorld` across edits so Typst's `comemo` incremental caches
        // and loaded `@preview` packages stay hot in RAM (`Source::replace` diffs O(edit)).
        let world = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match guard.world.take() {
                Some(mut existing) if existing.matches_target(workspace_root, entry_file) => {
                    existing.update_main_source(live_source);
                    existing
                }
                _ => EcclesiaTypstWorld::new(workspace_root, entry_file, live_source),
            }
        };

        // Compile on a dedicated 8 MiB stack thread with panic catching so deep packages never
        // overflow Windows' default 1–2 MiB blocking pool stack or leave the UI stuck compiling.
        let compile_res = run_on_large_stack(move || {
            let warned = typst::compile::<PagedDocument>(&world);
            (world, warned)
        });

        let (world, warned) = match compile_res {
            Ok(pair) => pair,
            Err(panic_msg) => {
                let rev = self.state.lock().map_or(0, |g| g.render_rev);
                return InProcessCompileOutput {
                    pages: Vec::new(),
                    links: Vec::new(),
                    text_layers: Vec::new(),
                    diagnostics: vec![TypstDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        message: format!("In-process Typst compiler failed: {panic_msg}"),
                        span: None,
                        hints: vec![],
                    }],
                    compile_time_ms: started.elapsed().as_millis() as u64,
                    render_rev: rev,
                    succeeded: false,
                };
            }
        };

        let mut diagnostics: Vec<TypstDiagnostic> = warned
            .warnings
            .iter()
            .map(|d| source_diagnostic_to_ecclesia(&world, d))
            .collect();

        match warned.output {
            Ok(doc) => {
                let doc = Arc::new(doc);
                let (rev, prev_page_cache) = {
                    let mut guard = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.render_rev = guard.render_rev.saturating_add(1);
                    guard.last_scale_bucket = scale_bucket;
                    let r = guard.render_rev;
                    guard.document = Some(Arc::clone(&doc));
                    guard.world = Some(world);
                    (r, guard.page_cache.clone())
                };

                let opts = RenderOptions {
                    pixel_per_pt: Scalar::new(f64::from(scale)),
                    render_bleed: false,
                };

                let total_pages = doc.pages().len();
                let eager_budget = max_eager_pages.max(1);
                let eager_lo = if eager_budget <= 2 {
                    priority_page.min(total_pages.saturating_sub(1))
                } else {
                    priority_page.saturating_sub(1)
                };
                let eager_hi = eager_lo
                    .saturating_add(eager_budget.saturating_sub(1))
                    .min(total_pages.saturating_sub(1));

                let mut pages: Vec<RenderedTypstPage> = Vec::with_capacity(total_pages);
                let mut links = Vec::new();
                let mut text_layers = Vec::with_capacity(total_pages);
                let mut next_page_cache = HashMap::with_capacity(total_pages);
                let mut pending_raster: Vec<(usize, f32, f32, u128)> = Vec::new();

                for (page_index, page) in doc.pages().iter().enumerate() {
                    let w_pt = (page.frame.width().to_pt() as f32).max(1.0);
                    let h_pt = (page.frame.height().to_pt() as f32).max(1.0);
                    let frame_hash = typst::utils::hash128(&page.frame);

                    // Fast path: if this page's compiled Frame is identical to the previous
                    // compile, reuse its text layer, links, and existing `RgbaPageBuffer`
                    // (`Arc::clone` in O(1)) — NEVER downgrading a sharper or already-rendered
                    // unchanged page back to a blank "Rendering page..." placeholder!
                    if let Some(cached) = prev_page_cache.get(&page_index)
                        && cached.frame_hash == frame_hash
                    {
                        let page_links = cached.links.clone();
                        let text_layer = cached.text_layer.clone();
                        links.extend(page_links.iter().cloned());
                        text_layers.push(text_layer.clone());

                        // Keep already-rendered RGBA buffer when scale is already sharp enough
                        // (e.g. fast typing at 1.35× while page is already cached at 2.75×),
                        // or when outside the eager window so unchanged pages never flash blank!
                        let in_eager = page_index >= eager_lo && page_index <= eager_hi;
                        if cached.dark_mode == dark_mode
                            && cached.page.is_rgba()
                            && (cached.scale_bucket + 15 >= scale_bucket || !in_eager)
                        {
                            pages.push(cached.page.clone());
                            next_page_cache.insert(page_index, cached.clone());
                            continue;
                        }

                        let placeholder = if cached.dark_mode == dark_mode && cached.page.is_rgba()
                        {
                            cached.page.clone()
                        } else {
                            RenderedTypstPage::lazy_placeholder(page_index, w_pt, h_pt, rev)
                        };
                        let placeholder_scale =
                            if cached.dark_mode == dark_mode && cached.page.is_rgba() {
                                cached.scale_bucket
                            } else {
                                scale_bucket
                            };
                        pages.push(placeholder.clone());
                        next_page_cache.insert(
                            page_index,
                            CachedPageEntry {
                                frame_hash,
                                scale_bucket: placeholder_scale,
                                dark_mode,
                                last_used_seq: rev,
                                page: placeholder,
                                text_layer,
                                links: page_links,
                            },
                        );
                        if in_eager {
                            pending_raster.push((page_index, w_pt, h_pt, frame_hash));
                        }
                        continue;
                    }

                    // Changed page: extract clickable links & native text runs from the layout frame.
                    let mut page_links = Vec::new();
                    let mut page_runs = Vec::new();
                    extract_frame_links_and_text(
                        &doc,
                        page_index,
                        &page.frame,
                        Transform::identity(),
                        &mut page_links,
                        &mut page_runs,
                    );
                    links.extend(page_links.iter().cloned());
                    let text_layer = PageTextLayer {
                        page_index,
                        width_pt: w_pt,
                        height_pt: h_pt,
                        runs: page_runs,
                    };
                    text_layers.push(text_layer.clone());

                    let placeholder =
                        RenderedTypstPage::lazy_placeholder(page_index, w_pt, h_pt, rev);
                    pages.push(placeholder.clone());
                    next_page_cache.insert(
                        page_index,
                        CachedPageEntry {
                            frame_hash,
                            scale_bucket,
                            dark_mode,
                            last_used_seq: rev,
                            page: placeholder,
                            text_layer,
                            links: page_links,
                        },
                    );
                    if page_index >= eager_lo && page_index <= eager_hi {
                        pending_raster.push((page_index, w_pt, h_pt, frame_hash));
                    }
                }

                // Parallel multi-core rasterization of eager pages (up to 4 CPU threads via
                // `std::thread::scope`, zero extra crates, `#![forbid(unsafe_code)]`).
                if !pending_raster.is_empty() {
                    let rendered_batch = rasterize_pages_parallel(
                        doc.pages(),
                        &pending_raster,
                        scale_bucket,
                        dark_mode,
                        rev,
                        &opts,
                    );
                    for rendered_page in rendered_batch {
                        let idx = rendered_page.page_index;
                        if let Some(slot) = pages.get_mut(idx) {
                            *slot = rendered_page.clone();
                        }
                        if let Some(entry) = next_page_cache.get_mut(&idx) {
                            entry.scale_bucket = scale_bucket;
                            entry.dark_mode = dark_mode;
                            entry.page = rendered_page;
                        }
                    }
                }

                // Store updated page cache and immediately enforce the strict LRU RGBA budget so
                // long multi-page documents never retain unbounded off-screen pixel buffers.
                {
                    let mut guard = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let seq = guard.next_seq();
                    for idx in eager_lo..=eager_hi {
                        if let Some(entry) = next_page_cache.get_mut(&idx) {
                            entry.last_used_seq = seq;
                        }
                    }
                    guard.page_cache = next_page_cache;
                    let protected: Vec<usize> = (eager_lo..=eager_hi).collect();
                    guard.evict_rgba_over_budget(&protected);
                }

                InProcessCompileOutput {
                    pages,
                    links,
                    text_layers,
                    diagnostics,
                    compile_time_ms: started.elapsed().as_millis() as u64,
                    render_rev: rev,
                    succeeded: true,
                }
            }
            Err(errors) => {
                for err in &errors {
                    diagnostics.push(source_diagnostic_to_ecclesia(&world, err));
                }
                // Keep the updated `world` so `typst-ide` hover/completions still work while editing!
                let rev = {
                    let mut guard = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.world = Some(world);
                    guard.render_rev
                };
                InProcessCompileOutput {
                    pages: Vec::new(),
                    links: Vec::new(),
                    text_layers: Vec::new(),
                    diagnostics,
                    compile_time_ms: started.elapsed().as_millis() as u64,
                    render_rev: rev,
                    succeeded: false,
                }
            }
        }
    }

    /// Re-rasterizes a single cached page directly from `Arc<PagedDocument>` into an in-memory
    /// straight-RGBA8 [`RgbaPageBuffer`] at an exact zoom scale (`pixel_per_pt` in `1.0..=6.0`)
    /// without recompiling the Typst document and with zero PNG encoding or disk I/O.
    #[must_use]
    pub fn render_page_at_scale(
        &self,
        page_index: usize,
        pixel_per_pt: f32,
        dark_mode: bool,
    ) -> Option<RenderedTypstPage> {
        let scale = sanitize_pixel_per_pt(pixel_per_pt);
        let scale_bucket = (scale * 100.0).round() as u32;
        let (doc, rev, cached_hit) = {
            let guard = self.state.lock().ok()?;
            let doc = guard.document.as_ref().map(Arc::clone)?;
            let hit = guard
                .page_cache
                .get(&page_index)
                .filter(|c| {
                    c.scale_bucket == scale_bucket && c.dark_mode == dark_mode && c.page.is_rgba()
                })
                .map(|c| c.page.clone());
            (doc, guard.render_rev, hit)
        };
        if let Some(hit) = cached_hit {
            return Some(hit);
        }
        let page = doc.pages().get(page_index)?;
        let w_pt = (page.frame.width().to_pt() as f32).max(1.0);
        let h_pt = (page.frame.height().to_pt() as f32).max(1.0);
        let frame_hash = typst::utils::hash128(&page.frame);
        let opts = RenderOptions {
            pixel_per_pt: Scalar::new(f64::from(scale)),
            render_bleed: false,
        };
        let rendered = rasterize_page_to_rgba(
            page,
            page_index,
            w_pt,
            h_pt,
            frame_hash,
            scale_bucket,
            dark_mode,
            rev,
            &opts,
        )?;
        if let Ok(mut guard) = self.state.lock() {
            let seq = guard.next_seq();
            if let Some(entry) = guard.page_cache.get_mut(&page_index)
                && entry.frame_hash == frame_hash
            {
                entry.scale_bucket = scale_bucket;
                entry.dark_mode = dark_mode;
                entry.last_used_seq = seq;
                entry.page = rendered.clone();
            }
            guard.evict_rgba_over_budget(&[page_index]);
        }
        Some(rendered)
    }

    /// Rasterizes ONLY the horizontal band `[y0_pt..y1_pt]` of `page_index` at exact physical
    /// `pixel_per_pt` (up to `6.0 px/pt` = `432 PPI`), snapping band edges to whole physical pixels
    /// so the overlaid bitmap aligns 1:1 with the screen pixel grid while using a fraction of the
    /// RAM and CPU of a full-page high-DPI raster.
    #[must_use]
    pub fn render_page_band(
        &self,
        page_index: usize,
        y0_pt: f32,
        y1_pt: f32,
        pixel_per_pt: f32,
        dark_mode: bool,
    ) -> Option<RenderedPageBand> {
        let scale = sanitize_pixel_per_pt(pixel_per_pt);
        let scale_bucket = (scale * 100.0).round() as u32;
        let (doc, rev) = {
            let guard = self.state.lock().ok()?;
            (guard.document.as_ref().map(Arc::clone)?, guard.render_rev)
        };
        let page = doc.pages().get(page_index)?;
        let w_pt = (page.frame.width().to_pt() as f32).max(1.0);
        let h_pt = (page.frame.height().to_pt() as f32).max(1.0);
        let raw_y0 = if y0_pt.is_finite() {
            y0_pt.clamp(0.0, h_pt)
        } else {
            0.0
        };
        let raw_y1 = if y1_pt.is_finite() {
            y1_pt.clamp(raw_y0, h_pt)
        } else {
            h_pt
        };
        if raw_y1 - raw_y0 < 1.0 {
            return None;
        }
        // Snap band boundaries onto whole physical pixels at `scale` for exact 1:1 sharpness.
        let max_h_px = (h_pt * scale).round().max(1.0);
        let y0_px = (raw_y0 * scale)
            .floor()
            .clamp(0.0, (max_h_px - 1.0).max(0.0));
        let y1_px = (raw_y1 * scale).ceil().clamp(y0_px + 1.0, max_h_px);
        let snapped_y0_pt = y0_px / scale;
        let snapped_y1_pt = y1_px / scale;
        let band_h_pt = (snapped_y1_pt - snapped_y0_pt).max(1.0 / scale);

        let mut cropped = Frame::soft(Size::new(
            Abs::pt(f64::from(w_pt)),
            Abs::pt(f64::from(band_h_pt)),
        ));
        cropped.push_frame(
            Point::new(Abs::zero(), Abs::pt(-f64::from(snapped_y0_pt))),
            page.frame.clone(),
        );
        let tile_page = typst_layout::Page {
            frame: cropped,
            fill: page.fill.clone(),
            numbering: page.numbering.clone(),
            bleed: Sides::default(),
            supplement: page.supplement.clone(),
            number: page.number,
        };
        let opts = RenderOptions {
            pixel_per_pt: Scalar::new(f64::from(scale)),
            render_bleed: false,
        };
        let pixmap = typst_render::render(&tile_page, &opts);
        let width = pixmap.width();
        let height = pixmap.height();
        let mut raw = pixmap.take();
        unpremultiply_tiny_skia_rgba_in_place(&mut raw);

        let y0_pt_x100 = (snapped_y0_pt * 100.0).round().max(0.0) as u32;
        let y1_pt_x100 = (snapped_y1_pt * 100.0).round().max(1.0) as u32;
        let frame_hash = typst::utils::hash128(&page.frame);
        let base_hash = frame_hash
            ^ (u128::from(scale_bucket).wrapping_mul(0x517C_C1B7_2722_0A95_2545_F491_4F6C_DD1D))
            ^ (u128::from(y0_pt_x100).wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C834))
            ^ (u128::from(y1_pt_x100).wrapping_mul(0xBF58_476D_1CE4_E5B9_94D0_49BB_1331_11EB))
            ^ (if dark_mode { 1 } else { 0 });
        let (pixels, content_hash) = if dark_mode {
            (
                recolor_rgba_for_theme(&raw, PreviewBackgroundTheme::Dark, true),
                themed_rgba_content_hash(base_hash, PreviewBackgroundTheme::Dark, true),
            )
        } else {
            (Arc::from(raw), base_hash)
        };
        let rgba_buffer = RgbaPageBuffer::new(width, height, content_hash, pixels)?;
        Some(RenderedPageBand {
            page_index,
            y0_pt_x100,
            y1_pt_x100,
            scale_bucket,
            render_rev: rev,
            rgba_buffer,
            themed_rgba_buffer: None,
        })
    }

    /// Total resident RGBA pixel bytes currently retained in this session's page cache.
    #[must_use]
    pub fn cached_rgba_bytes(&self) -> usize {
        self.state
            .lock()
            .map_or(0, |guard| guard.total_rgba_bytes())
    }

    /// Re-rasterizes a batch of cached pages in parallel across CPU cores directly from
    /// `Arc<PagedDocument>` into straight-RGBA8 [`RgbaPageBuffer`]s without recompiling.
    #[must_use]
    pub fn render_pages_at_scale(
        &self,
        page_indices: &[usize],
        pixel_per_pt: f32,
        dark_mode: bool,
    ) -> Vec<RenderedTypstPage> {
        if page_indices.is_empty() {
            return Vec::new();
        }
        let scale = sanitize_pixel_per_pt(pixel_per_pt);
        let scale_bucket = (scale * 100.0).round() as u32;
        let (doc, rev, mut cached_hits, to_render_indices) = {
            let Ok(guard) = self.state.lock() else {
                return Vec::new();
            };
            let Some(doc) = guard.document.as_ref().map(Arc::clone) else {
                return Vec::new();
            };
            let total = doc.pages().len();
            let mut hits = Vec::new();
            let mut misses = Vec::new();
            for &idx in page_indices {
                if idx >= total {
                    continue;
                }
                if let Some(hit) = guard
                    .page_cache
                    .get(&idx)
                    .filter(|c| {
                        c.scale_bucket == scale_bucket
                            && c.dark_mode == dark_mode
                            && c.page.is_rgba()
                    })
                    .map(|c| c.page.clone())
                {
                    hits.push(hit);
                } else {
                    misses.push(idx);
                }
            }
            (doc, guard.render_rev, hits, misses)
        };
        if to_render_indices.is_empty() {
            return cached_hits;
        }
        let jobs: Vec<(usize, f32, f32, u128)> = to_render_indices
            .into_iter()
            .filter_map(|idx| {
                let page = doc.pages().get(idx)?;
                let w_pt = (page.frame.width().to_pt() as f32).max(1.0);
                let h_pt = (page.frame.height().to_pt() as f32).max(1.0);
                let frame_hash = typst::utils::hash128(&page.frame);
                Some((idx, w_pt, h_pt, frame_hash))
            })
            .collect();
        let opts = RenderOptions {
            pixel_per_pt: Scalar::new(f64::from(scale)),
            render_bleed: false,
        };
        let rendered =
            rasterize_pages_parallel(doc.pages(), &jobs, scale_bucket, dark_mode, rev, &opts);
        if let Ok(mut guard) = self.state.lock() {
            let seq = guard.next_seq();
            for ((idx, _, _, frame_hash), page) in jobs.iter().zip(rendered.iter()) {
                if page.page_index == *idx
                    && let Some(entry) = guard.page_cache.get_mut(idx)
                    && entry.frame_hash == *frame_hash
                {
                    entry.scale_bucket = scale_bucket;
                    entry.dark_mode = dark_mode;
                    entry.last_used_seq = seq;
                    entry.page = page.clone();
                }
            }
            guard.evict_rgba_over_budget(page_indices);
        }
        cached_hits.extend(rendered);
        cached_hits
    }

    /// Compiles `live_source` into a live Typst `HtmlDocument` (`typst.app` HTML preview mode),
    /// returning both pretty raw HTML5 and a clean Markdown projection for native rendering.
    pub fn compile_html(
        &self,
        workspace_root: &Path,
        entry_file: &Path,
        live_source: &str,
    ) -> Result<InProcessHtmlOutput, Vec<TypstDiagnostic>> {
        let started = Instant::now();
        let world = EcclesiaTypstWorld::new(workspace_root, entry_file, live_source);
        let (world, warned) = run_on_large_stack(move || {
            let warned = typst::compile::<HtmlDocument>(&world);
            (world, warned)
        })
        .map_err(|msg| {
            vec![TypstDiagnostic {
                severity: DiagnosticSeverity::Error,
                message: format!("In-process HTML compiler failed: {msg}"),
                span: None,
                hints: vec![],
            }]
        })?;
        let warnings: Vec<TypstDiagnostic> = warned
            .warnings
            .iter()
            .map(|d| source_diagnostic_to_ecclesia(&world, d))
            .collect();

        match warned.output {
            Ok(doc) => {
                let html_source =
                    typst_html::html(&doc, &HtmlOptions { pretty: true }).map_err(|errs| {
                        errs.iter()
                            .map(|d| source_diagnostic_to_ecclesia(&world, d))
                            .collect::<Vec<_>>()
                    })?;
                let preview_markdown = html_document_to_preview_markdown(&doc);
                Ok(InProcessHtmlOutput {
                    html_source,
                    preview_markdown,
                    warnings,
                    compile_time_ms: started.elapsed().as_millis() as u64,
                })
            }
            Err(errs) => Err(errs
                .iter()
                .map(|d| source_diagnostic_to_ecclesia(&world, d))
                .collect()),
        }
    }

    /// Computes a live rich `typst-ide` hover tooltip at 0-based `(line, utf16_col)` combining
    /// full Typst 0.15.1 reflection (built-in functions, parameters, enum string values, types,
    /// modules, and symbols), live evaluated expression values (`#let x = 2 + 2; #x` -> `4`), and
    /// user `#let` `///` tidy documentation comments.
    #[must_use]
    pub fn ide_hover_tooltip(&self, line: u32, utf16_col: u32) -> Option<LspHoverInfo> {
        let guard = self.state.try_lock().ok()?;
        let world = guard.world.as_ref()?;
        let source = world.main_source();
        let source_text = source.text();
        let byte_offset = utf16_line_col_to_byte(&source, line, utf16_col);
        let doc = guard.document.as_deref();

        // 1. AST-aware Typst 0.15.1 reflection: named parameter keys, string enum values,
        //    built-in functions, types, modules, and symbols.
        if let Some(markdown) =
            reflect_hover_markdown_at_offset(world, doc, &source, source_text, byte_offset)
        {
            return Some(build_lsp_hover_info(markdown, line));
        }

        let tip = typst_ide::tooltip(world, doc, &source, byte_offset, Side::After)
            .or_else(|| typst_ide::tooltip(world, doc, &source, byte_offset, Side::Before));

        let evaluated_code = match &tip {
            Some(Tooltip::Code(code)) => Some(code.as_str()),
            _ => None,
        };

        let is_user_defined = matches!(
            typst_ide::definition(world, doc, &source, byte_offset, Side::After)
                .or_else(|| typst_ide::definition(world, doc, &source, byte_offset, Side::Before)),
            Some(Definition::Span(_))
        );

        let cursor_ctx = detect_typst_context(source_text, byte_offset);
        if let Some(tok) = extract_hovered_typst_token(source_text, byte_offset) {
            let in_typst_syntax = tip.is_some()
                || tok.has_hash_prefix
                || tok.rule_token.is_some()
                || matches!(
                    cursor_ctx,
                    TypstCursorContext::Code
                        | TypstCursorContext::MathInline
                        | TypstCursorContext::MathDisplay
                );

            if in_typst_syntax && !tok.is_named_arg_label {
                // 2. User-defined `#let` / `let` symbols with `///` tidy documentation comments.
                if let Some(tidy_md) = extract_tidy_doc_comment(source_text, &tok.bare_name) {
                    let markdown = if let Some(val) = evaluated_code
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !tidy_md.contains(s))
                    {
                        format!("**Evaluated value**\n\n```typst\n{val}\n```\n\n---\n\n{tidy_md}")
                    } else {
                        tidy_md
                    };
                    return Some(build_lsp_hover_info(markdown, line));
                }

                // 3. Fallback reflection against Typst 0.15.1 stdlib (dead code, `#set <elem>`,
                //    or uncompiled dotted paths) when not shadowed by a user definition.
                if !is_user_defined {
                    if let Some((_, md)) = tok
                        .rule_token
                        .as_deref()
                        .and_then(lookup_typst_doc_target)
                        .or_else(|| lookup_typst_doc_target(&tok.symbol_token))
                        .or_else(|| lookup_typst_doc_target(&tok.bare_name))
                    {
                        return Some(build_lsp_hover_info(md, line));
                    }

                    // 4. Static offline command catalog fallback (syntax keywords, etc.).
                    let doc_entry = tok
                        .rule_token
                        .as_deref()
                        .and_then(lookup_typst_doc)
                        .or_else(|| lookup_typst_doc(&tok.symbol_token))
                        .or_else(|| lookup_typst_doc(&tok.bare_name));
                    if let Some(entry) = doc_entry {
                        let markdown = build_rich_typst_hover_markdown(entry, evaluated_code);
                        return Some(build_lsp_hover_info(markdown, line));
                    }
                }
            }
        }

        // 5. Fallback to raw `typst-ide` tooltip (live values, lengths, fonts, labels).
        let tip = tip?;
        let (contents, markdown) = match tip {
            Tooltip::Text(t) => {
                let s = t.to_string();
                (s.clone(), s)
            }
            Tooltip::Code(code) => {
                let c = code.to_string();
                let md = format!("**Evaluated value**\n\n```typst\n{c}\n```");
                (c, md)
            }
        };

        Some(LspHoverInfo {
            contents,
            markdown,
            periscope_svg_uri: None,
            range_start_line: Some(line),
            range_end_line: Some(line),
        })
    }

    /// Resolves a click at `(page_index, x_pt, y_pt)` on a compiled preview page via `typst-ide`:
    /// opens clicked links (`ExternalUrl` / `InternalPage`) or jumps straight to source (`SourceLocation`).
    #[must_use]
    pub fn ide_jump_from_click(
        &self,
        page_index: usize,
        x_pt: f32,
        y_pt: f32,
    ) -> Option<InProcessJump> {
        let guard = self.state.lock().ok()?;
        let world = guard.world.as_ref()?;
        let doc = guard.document.as_ref()?;
        let page = NonZeroUsize::new(page_index.saturating_add(1))?;
        let pos = PagedPosition {
            page,
            point: Point::new(Abs::pt(f64::from(x_pt)), Abs::pt(f64::from(y_pt))),
        };
        let jump = typst_ide::jump_from_click(world, doc.as_ref(), &pos)?;
        match jump {
            Jump::Url(url) => Some(InProcessJump::ExternalUrl(url.as_str().to_owned())),
            Jump::Position(target) => Some(InProcessJump::InternalPage(PreviewJumpTarget {
                page_index: target.page.get().saturating_sub(1),
                x_pt: target.point.x.to_pt() as f32,
                y_pt: target.point.y.to_pt() as f32,
                seq: 0,
            })),
            Jump::File(file_id, byte_offset) => {
                let src = world.source(file_id).ok()?;
                let (line, col) = byte_to_utf16_line_col(&src, byte_offset);
                let filepath = world.resolve_file_id_path(file_id)?;
                Some(InProcessJump::SourceLocation(EditorJumpTarget {
                    filepath,
                    start_line: line as usize,
                    start_col: col as usize,
                    end_line: line as usize,
                    end_col: col as usize,
                    seq: 0,
                }))
            }
        }
    }

    /// Resolves an editor cursor `(line, utf16_col)` to its rendered preview page coordinates
    /// completely in-process via `typst_ide::jump_from_cursor`.
    #[must_use]
    pub fn ide_jump_from_cursor(&self, line: u32, utf16_col: u32) -> Option<PreviewJumpTarget> {
        let guard = self.state.lock().ok()?;
        let world = guard.world.as_ref()?;
        let doc = guard.document.as_ref()?;
        let source = world.main_source();
        let byte_offset = utf16_line_col_to_byte(&source, line, utf16_col);
        let positions = typst_ide::jump_from_cursor(doc.as_ref(), &source, byte_offset);
        let first = positions.first()?;
        Some(PreviewJumpTarget {
            page_index: first.page.get().saturating_sub(1),
            x_pt: first.point.x.to_pt() as f32,
            y_pt: first.point.y.to_pt() as f32,
            seq: 0,
        })
    }

    /// Computes offline `typst-ide` completions at 0-based `(line, utf16_col)`.
    #[must_use]
    pub fn ide_autocomplete(
        &self,
        line: u32,
        utf16_col: u32,
        explicit: bool,
    ) -> Vec<LspCompletionItem> {
        let Ok(guard) = self.state.lock() else {
            return Vec::new();
        };
        let Some(world) = guard.world.as_ref() else {
            return Vec::new();
        };
        let source = world.main_source();
        let byte_offset = utf16_line_col_to_byte(&source, line, utf16_col);
        let doc = guard.document.as_deref();

        let Some((_from, items)) =
            typst_ide::autocomplete(world, doc, &source, byte_offset, explicit)
        else {
            return Vec::new();
        };

        items
            .into_iter()
            .take(40)
            .map(|c| {
                let kind = match c.kind {
                    CompletionKind::Syntax => "Keyword",
                    CompletionKind::Func => "Function",
                    CompletionKind::Type => "Type",
                    CompletionKind::Param => "Property",
                    CompletionKind::Constant => "Constant",
                    CompletionKind::Path => "File",
                    CompletionKind::Package => "Module",
                    CompletionKind::Label => "Reference",
                    CompletionKind::Font => "Value",
                    CompletionKind::Symbol(_) => "Constant",
                }
                .to_owned();
                let raw_apply = c.apply.as_deref().unwrap_or(c.label.as_str()).to_owned();
                let is_snippet = raw_apply.contains("${");
                LspCompletionItem {
                    label: c.label.to_string(),
                    kind,
                    detail: c.detail.as_ref().map(ToString::to_string),
                    documentation: c.detail.as_ref().map(ToString::to_string),
                    insert_text: raw_apply,
                    is_snippet,
                    additional_text_edits: Vec::new(),
                }
            })
            .collect()
    }

    /// Resolves Go to Definition at 0-based `(line, utf16_col)` via `typst_ide::definition`.
    #[must_use]
    pub fn ide_definition(&self, line: u32, utf16_col: u32) -> Option<LspLocation> {
        let guard = self.state.lock().ok()?;
        let world = guard.world.as_ref()?;
        let source = world.main_source();
        let byte_offset = utf16_line_col_to_byte(&source, line, utf16_col);
        let doc = guard.document.as_deref();

        let def = typst_ide::definition(world, doc, &source, byte_offset, Side::After)
            .or_else(|| typst_ide::definition(world, doc, &source, byte_offset, Side::Before))?;

        match def {
            Definition::Span(span) => {
                let id = span.id()?;
                let range = world.range(span)?;
                let target_src = world.source(id).ok()?;
                let (sl, sc) = byte_to_utf16_line_col(&target_src, range.start);
                let (el, ec) = byte_to_utf16_line_col(&target_src, range.end);
                let path = world.resolve_file_id_path(id)?;
                Some(LspLocation {
                    uri: TinymistLspClient::path_to_file_uri(&path),
                    start_line: sl,
                    start_col: sc,
                    end_line: el,
                    end_col: ec,
                })
            }
            Definition::File(file_id) => {
                let path = world.resolve_file_id_path(file_id)?;
                Some(LspLocation {
                    uri: TinymistLspClient::path_to_file_uri(&path),
                    start_line: 0,
                    start_col: 0,
                    end_line: 0,
                    end_col: 0,
                })
            }
            Definition::Std(_) => None,
        }
    }

    /// Returns the number of pages in the currently cached [`PagedDocument`], if compiled.
    #[must_use]
    pub fn cached_page_count(&self) -> usize {
        self.state
            .lock()
            .ok()
            .and_then(|g| g.document.as_ref().map(|d| d.pages().len()))
            .unwrap_or(0)
    }

    /// Returns the latest compiled revision number.
    #[must_use]
    pub fn render_rev(&self) -> u64 {
        self.state.lock().ok().map_or(0, |g| g.render_rev)
    }
}

impl Default for InProcessTypstSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Pure-Rust in-process [`TypstCompilerBackend`] supporting PDF, PDF/A, PDF/UA, PNG, SVG, and HTML
/// exports with zero external `typst.exe` binary required.
#[derive(Debug, Default, Clone, Copy)]
pub struct InProcessTypstBackend;

impl InProcessTypstBackend {
    /// Creates a new in-process Typst compiler backend.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl TypstCompilerBackend for InProcessTypstBackend {
    fn backend_name(&self) -> &'static str {
        "in-process-typst-0.15"
    }

    fn compile_document(
        &self,
        entry: &Path,
        config: &TinymistConfig,
        format: &ExportFormat,
        output_path: &Path,
    ) -> Result<CompileOutput, BackendError> {
        let started = Instant::now();
        let source_text =
            fs::read_to_string(entry).map_err(|source| BackendError::ProcessSpawn {
                binary: self.backend_name().to_owned(),
                source,
            })?;
        let root = config
            .root_path
            .as_deref()
            .unwrap_or_else(|| entry.parent().unwrap_or_else(|| Path::new(".")));
        let world = EcclesiaTypstWorld::new(root, entry, &source_text);

        if let Some(parent) = output_path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        match format {
            ExportFormat::Html => {
                let warned = typst::compile::<HtmlDocument>(&world);
                let mut diagnostics: Vec<TypstDiagnostic> = warned
                    .warnings
                    .iter()
                    .map(|d| source_diagnostic_to_ecclesia(&world, d))
                    .collect();
                match warned.output {
                    Ok(doc) => {
                        let html = typst_html::html(&doc, &HtmlOptions { pretty: true }).map_err(
                            |errs| BackendError::CompilationFailed {
                                binary: self.backend_name().to_owned(),
                                code: Some(1),
                                stderr: format_source_diagnostics(&world, &errs),
                            },
                        )?;
                        fs::write(output_path, html.as_bytes()).map_err(|source| {
                            BackendError::ProcessSpawn {
                                binary: self.backend_name().to_owned(),
                                source,
                            }
                        })?;
                        Ok(CompileOutput {
                            diagnostics,
                            pages: Vec::new(),
                            spatial_index: PreviewSpatialIndex::default(),
                            output_artifact: Some(output_path.to_path_buf()),
                            stdout_payload: None,
                            compile_time_ms: started.elapsed().as_millis() as u64,
                            profile_samples: Vec::new(),
                        })
                    }
                    Err(errs) => {
                        diagnostics.extend(
                            errs.iter()
                                .map(|d| source_diagnostic_to_ecclesia(&world, d)),
                        );
                        Err(BackendError::CompilationFailed {
                            binary: self.backend_name().to_owned(),
                            code: Some(1),
                            stderr: format_source_diagnostics(&world, &errs),
                        })
                    }
                }
            }
            ExportFormat::Pdf(standard) => {
                let warned = typst::compile::<PagedDocument>(&world);
                let diagnostics: Vec<TypstDiagnostic> = warned
                    .warnings
                    .iter()
                    .map(|d| source_diagnostic_to_ecclesia(&world, d))
                    .collect();
                let doc = warned
                    .output
                    .map_err(|errs| BackendError::CompilationFailed {
                        binary: self.backend_name().to_owned(),
                        code: Some(1),
                        stderr: format_source_diagnostics(&world, &errs),
                    })?;

                let pdf_std = match standard {
                    PdfStandard::Pdf17 => TypstPdfStandard::V_1_7,
                    PdfStandard::PdfA2b => TypstPdfStandard::A_2b,
                    PdfStandard::PdfA3b => TypstPdfStandard::A_3b,
                    PdfStandard::PdfUa1 => TypstPdfStandard::Ua_1,
                };
                let standards = PdfStandards::new(&[pdf_std]).unwrap_or_default();
                let pdf_opts = PdfOptions {
                    standards,
                    ..PdfOptions::default()
                };
                let bytes = typst_pdf::pdf(&doc, &pdf_opts).map_err(|errs| {
                    BackendError::CompilationFailed {
                        binary: self.backend_name().to_owned(),
                        code: Some(1),
                        stderr: format_source_diagnostics(&world, &errs),
                    }
                })?;
                fs::write(output_path, &bytes).map_err(|source| BackendError::ProcessSpawn {
                    binary: self.backend_name().to_owned(),
                    source,
                })?;
                Ok(CompileOutput {
                    diagnostics,
                    pages: paged_doc_to_meta(&doc),
                    spatial_index: PreviewSpatialIndex::default(),
                    output_artifact: Some(output_path.to_path_buf()),
                    stdout_payload: None,
                    compile_time_ms: started.elapsed().as_millis() as u64,
                    profile_samples: Vec::new(),
                })
            }
            ExportFormat::Png { ppi, merged } => {
                let warned = typst::compile::<PagedDocument>(&world);
                let diagnostics: Vec<TypstDiagnostic> = warned
                    .warnings
                    .iter()
                    .map(|d| source_diagnostic_to_ecclesia(&world, d))
                    .collect();
                let doc = warned
                    .output
                    .map_err(|errs| BackendError::CompilationFailed {
                        binary: self.backend_name().to_owned(),
                        code: Some(1),
                        stderr: format_source_diagnostics(&world, &errs),
                    })?;
                let scale = (f64::from((*ppi).max(72)) / 72.0).clamp(1.0, 8.0);
                let opts = RenderOptions {
                    pixel_per_pt: Scalar::new(scale),
                    render_bleed: false,
                };
                let pixmap = if *merged || doc.pages().len() <= 1 {
                    typst_render::render_merged(&doc, &opts, Abs::pt(12.0), None)
                } else {
                    typst_render::render(&doc.pages()[0], &opts)
                };
                let png_bytes =
                    pixmap
                        .encode_png()
                        .map_err(|err| BackendError::CompilationFailed {
                            binary: self.backend_name().to_owned(),
                            code: Some(1),
                            stderr: format!("PNG encode failed: {err}"),
                        })?;
                fs::write(output_path, &png_bytes).map_err(|source| {
                    BackendError::ProcessSpawn {
                        binary: self.backend_name().to_owned(),
                        source,
                    }
                })?;
                Ok(CompileOutput {
                    diagnostics,
                    pages: paged_doc_to_meta(&doc),
                    spatial_index: PreviewSpatialIndex::default(),
                    output_artifact: Some(output_path.to_path_buf()),
                    stdout_payload: None,
                    compile_time_ms: started.elapsed().as_millis() as u64,
                    profile_samples: Vec::new(),
                })
            }
            ExportFormat::Svg { .. } => {
                let warned = typst::compile::<PagedDocument>(&world);
                let diagnostics: Vec<TypstDiagnostic> = warned
                    .warnings
                    .iter()
                    .map(|d| source_diagnostic_to_ecclesia(&world, d))
                    .collect();
                let doc = warned
                    .output
                    .map_err(|errs| BackendError::CompilationFailed {
                        binary: self.backend_name().to_owned(),
                        code: Some(1),
                        stderr: format_source_diagnostics(&world, &errs),
                    })?;
                let svg_str = doc
                    .pages()
                    .first()
                    .map(|p| typst_svg::svg(p, &SvgOptions::default()))
                    .unwrap_or_default();
                fs::write(output_path, svg_str.as_bytes()).map_err(|source| {
                    BackendError::ProcessSpawn {
                        binary: self.backend_name().to_owned(),
                        source,
                    }
                })?;
                Ok(CompileOutput {
                    diagnostics,
                    pages: paged_doc_to_meta(&doc),
                    spatial_index: PreviewSpatialIndex::default(),
                    output_artifact: Some(output_path.to_path_buf()),
                    stdout_payload: None,
                    compile_time_ms: started.elapsed().as_millis() as u64,
                    profile_samples: Vec::new(),
                })
            }
            _ => Err(BackendError::CompilationFailed {
                binary: self.backend_name().to_owned(),
                code: Some(1),
                stderr: format!(
                    "Format `{format:?}` requires the external `typst`/`tinymist` CLI sidecar"
                ),
            }),
        }
    }

    fn clear_cache(&self) -> Result<(), BackendError> {
        typst::comemo::evict(0);
        Ok(())
    }
}

// =============================================================================
// Internal Helpers: Frame Traversal, HTML -> Markdown, Coordinates & Packages
// =============================================================================

fn sanitize_pixel_per_pt(pixel_per_pt: f32) -> f32 {
    if pixel_per_pt.is_finite() {
        pixel_per_pt.clamp(MIN_RENDER_PIXEL_PER_PT, MAX_RENDER_PIXEL_PER_PT)
    } else {
        DEFAULT_PREVIEW_PIXEL_PER_PT
    }
}

fn canonicalize_soft(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_windows_unc_prefix(resolved)
}

fn strip_windows_unc_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path
}

/// Runs `f` on a persistent reusable 8 MiB stack worker thread wrapped in `catch_unwind` so
/// complex Typst packages/templates never overflow Windows' 1–2 MiB default stack and live
/// incremental compiles avoid per-keystroke OS thread creation overhead (< 0.05 ms dispatch).
pub(crate) fn run_on_large_stack<R: Send + 'static>(
    f: impl FnOnce() -> R + Send + 'static,
) -> Result<R, String> {
    type Job = Box<dyn FnOnce() + Send + 'static>;
    static WORKER_TX: OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<Job>>> = OnceLock::new();

    let tx = WORKER_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("ecclesia-typst-compile".to_owned())
            .stack_size(TYPST_COMPILE_STACK_BYTES)
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
        std::sync::Mutex::new(tx)
    });

    let (res_tx, res_rx) = std::sync::mpsc::sync_channel::<std::thread::Result<R>>(1);
    let job: Job = Box::new(move || {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        let _ = res_tx.send(out);
    });

    {
        let sender = tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        sender
            .send(job)
            .map_err(|_| "Typst compiler worker channel closed".to_owned())?;
    }

    match res_rx.recv() {
        Ok(Ok(val)) => Ok(val),
        Ok(Err(payload)) => {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "internal panic during Typst compilation".to_owned());
            Err(msg)
        }
        Err(_) => Err("Typst compiler thread terminated unexpectedly".to_owned()),
    }
}

/// Rasterizes a compiled Typst page straight into an in-memory straight-RGBA8 [`RenderedTypstPage`]
/// (zero PNG compression, zero disk I/O).
#[allow(clippy::too_many_arguments)]
fn rasterize_pages_parallel(
    doc_pages: &[typst_layout::Page],
    jobs: &[(usize, f32, f32, u128)],
    scale_bucket: u32,
    dark_mode: bool,
    render_rev: u64,
    opts: &RenderOptions,
) -> Vec<RenderedTypstPage> {
    if jobs.len() <= 1 {
        return jobs
            .iter()
            .filter_map(|&(idx, w_pt, h_pt, frame_hash)| {
                let page = doc_pages.get(idx)?;
                rasterize_page_to_rgba(
                    page,
                    idx,
                    w_pt,
                    h_pt,
                    frame_hash,
                    scale_bucket,
                    dark_mode,
                    render_rev,
                    opts,
                )
            })
            .collect();
    }
    let worker_count = std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(2)
        .clamp(1, 4)
        .min(jobs.len());
    let chunk_size = jobs.len().div_ceil(worker_count);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for chunk in jobs.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                chunk
                    .iter()
                    .filter_map(|&(idx, w_pt, h_pt, frame_hash)| {
                        let page = doc_pages.get(idx)?;
                        rasterize_page_to_rgba(
                            page,
                            idx,
                            w_pt,
                            h_pt,
                            frame_hash,
                            scale_bucket,
                            dark_mode,
                            render_rev,
                            opts,
                        )
                    })
                    .collect::<Vec<_>>()
            }));
        }
        let mut out = Vec::with_capacity(jobs.len());
        for handle in handles {
            if let Ok(part) = handle.join() {
                out.extend(part);
            }
        }
        out
    })
}

#[allow(clippy::too_many_arguments)]
fn rasterize_page_to_rgba(
    page: &typst_layout::Page,
    page_index: usize,
    width_pt: f32,
    height_pt: f32,
    frame_hash: u128,
    scale_bucket: u32,
    dark_mode: bool,
    render_rev: u64,
    opts: &RenderOptions,
) -> Option<RenderedTypstPage> {
    let pixmap = typst_render::render(page, opts);
    let width = pixmap.width();
    let height = pixmap.height();
    let mut raw = pixmap.take();
    unpremultiply_tiny_skia_rgba_in_place(&mut raw);
    let base_hash = frame_hash
        ^ (u128::from(scale_bucket).wrapping_mul(0x517C_C1B7_2722_0A95_2545_F491_4F6C_DD1D))
        ^ (if dark_mode { 1 } else { 0 });
    let (pixels, content_hash) = if dark_mode {
        (
            recolor_rgba_for_theme(&raw, PreviewBackgroundTheme::Dark, true),
            themed_rgba_content_hash(base_hash, PreviewBackgroundTheme::Dark, true),
        )
    } else {
        (Arc::from(raw), base_hash)
    };
    let buf = RgbaPageBuffer::new(width, height, content_hash, pixels)?;
    Some(RenderedTypstPage::from_rgba_buffer(
        page_index, buf, width_pt, height_pt, render_rev,
    ))
}

fn read_file_bytes(path: &Path) -> FileResult<Vec<u8>> {
    fs::read(path).map_err(|err| FileError::from_io(err, path))
}

fn discover_local_package_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(data_dir) = dirs::data_dir() {
        roots.push(data_dir.join("typst").join("packages"));
    }
    if let Some(cache_dir) = dirs::cache_dir() {
        roots.push(cache_dir.join("typst").join("packages"));
    }
    roots
}

fn resolve_local_package_file(
    roots: &[PathBuf],
    pkg: &TypstPackageSpec,
    vpath: &VirtualPath,
) -> Option<PathBuf> {
    let subdir = format!("{}/{}/{}", pkg.namespace, pkg.name, pkg.version);
    for root in roots {
        let pkg_dir = root.join(&subdir);
        if pkg_dir.is_dir()
            && let Ok(resolved) = vpath.realize(&pkg_dir)
            && resolved.is_file()
        {
            return Some(resolved);
        }
    }
    None
}

fn paged_doc_to_meta(doc: &PagedDocument) -> Vec<CompiledPageMeta> {
    doc.pages()
        .iter()
        .enumerate()
        .map(|(page_index, page)| CompiledPageMeta {
            page_index,
            width_pt: page.frame.width().to_pt() as f32,
            height_pt: page.frame.height().to_pt() as f32,
            vector_payload: None,
        })
        .collect()
}

fn extract_frame_links_and_text(
    doc: &PagedDocument,
    page_index: usize,
    frame: &Frame,
    ts: Transform,
    links: &mut Vec<PreviewLinkHotspot>,
    runs: &mut Vec<TextRun>,
) {
    for (pos, item) in frame.items() {
        let item_ts = ts.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => {
                let group_ts = item_ts.pre_concat(group.transform);
                extract_frame_links_and_text(doc, page_index, &group.frame, group_ts, links, runs);
            }
            FrameItem::Link(dest, size) => {
                let (x_pt, y_pt, w_pt, h_pt) = transformed_rect_pt(item_ts, *size);
                if w_pt < 0.5 || h_pt < 0.5 {
                    continue;
                }
                let resolved = match dest {
                    Destination::Url(url) => {
                        let s = url.as_str().to_owned();
                        Some((PreviewLinkTarget::ExternalUrl(s.clone()), s))
                    }
                    Destination::Position(p) => {
                        let target_page = p.page.get().saturating_sub(1);
                        let lbl = format!("Jump to Page {}", target_page + 1);
                        Some((
                            PreviewLinkTarget::InternalPage {
                                page_index: target_page,
                                x_pt: p.point.x.to_pt() as f32,
                                y_pt: p.point.y.to_pt() as f32,
                            },
                            lbl,
                        ))
                    }
                    Destination::Location(loc) => doc.introspector().position(*loc).map(|p| {
                        let target_page = p.page.get().saturating_sub(1);
                        let lbl = format!("Jump to Page {}", target_page + 1);
                        (
                            PreviewLinkTarget::InternalPage {
                                page_index: target_page,
                                x_pt: p.point.x.to_pt() as f32,
                                y_pt: p.point.y.to_pt() as f32,
                            },
                            lbl,
                        )
                    }),
                };
                if let Some((target, label)) = resolved {
                    links.push(PreviewLinkHotspot {
                        page_index,
                        x_pt,
                        y_pt,
                        w_pt,
                        h_pt,
                        target,
                        label,
                    });
                }
            }
            FrameItem::Text(text_item) => {
                let text = text_item.text.as_str();
                if text.is_empty() {
                    continue;
                }
                let width = (text_item.width().to_pt() as f32).max(1.0);
                let font_size = (text_item.size.to_pt() as f32).max(4.0);
                let baseline_pt = Point::zero().transform(item_ts);
                let end_pt = Point::new(Abs::pt(f64::from(width)), Abs::zero()).transform(item_ts);
                let bx = baseline_pt.x.to_pt() as f32;
                let ex = end_pt.x.to_pt() as f32;
                let by = baseline_pt.y.to_pt() as f32;
                let x_pt = bx.min(ex);
                let width_pt = (ex - bx).abs().max(width * 0.5);
                let height_pt = (font_size * 1.15).max(6.0);
                let y_pt = (by - font_size * 0.85).max(0.0);
                runs.push(TextRun {
                    text: text.to_owned(),
                    x_pt,
                    y_pt,
                    width_pt,
                    height_pt,
                    font_size_pt: font_size,
                });
            }
            FrameItem::Shape(..) | FrameItem::Image(..) | FrameItem::Tag(..) => {}
        }
    }
}

fn transformed_rect_pt(ts: Transform, size: Size) -> (f32, f32, f32, f32) {
    let corners = [
        Point::zero().transform(ts),
        Point::new(size.x, Abs::zero()).transform(ts),
        Point::new(Abs::zero(), size.y).transform(ts),
        Point::new(size.x, size.y).transform(ts),
    ];
    let min_x = corners
        .iter()
        .map(|p| p.x.to_pt() as f32)
        .fold(f32::INFINITY, f32::min);
    let min_y = corners
        .iter()
        .map(|p| p.y.to_pt() as f32)
        .fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|p| p.x.to_pt() as f32)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|p| p.y.to_pt() as f32)
        .fold(f32::NEG_INFINITY, f32::max);
    (
        min_x.max(0.0),
        min_y.max(0.0),
        (max_x - min_x).max(0.0),
        (max_y - min_y).max(0.0),
    )
}

fn source_diagnostic_to_ecclesia(
    world: &EcclesiaTypstWorld,
    diag: &SourceDiagnostic,
) -> TypstDiagnostic {
    let severity = match diag.severity {
        Severity::Error => DiagnosticSeverity::Error,
        Severity::Warning => DiagnosticSeverity::Warning,
    };
    let span = diag_span_to_source_span(world, diag.span);
    let hints = diag.hints.iter().map(|h| h.v.to_string()).collect();
    TypstDiagnostic {
        severity,
        message: diag.message.to_string(),
        span,
        hints,
    }
}

fn diag_span_to_source_span(world: &EcclesiaTypstWorld, span: DiagSpan) -> Option<SourceSpan> {
    let id = span.id()?;
    let range = world.range(span)?;
    let source = world.source(id).ok()?;
    let (line0, col0) = byte_to_utf16_line_col(&source, range.start);
    let file = world
        .resolve_file_id_path(id)
        .unwrap_or_else(|| PathBuf::from(id.vpath().get_without_slash()));
    Some(SourceSpan {
        file,
        start_byte: range.start,
        end_byte: range.end,
        line: (line0 as usize).saturating_add(1),
        col: (col0 as usize).saturating_add(1),
    })
}

fn format_source_diagnostics(world: &EcclesiaTypstWorld, errs: &[SourceDiagnostic]) -> String {
    errs.iter()
        .map(|d| {
            let loc = diag_span_to_source_span(world, d.span)
                .map(|s| format!("line {}:{}: ", s.line, s.col))
                .unwrap_or_default();
            format!("{loc}{}", d.message)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn utf16_line_col_to_byte(source: &Source, line: u32, utf16_col: u32) -> usize {
    let lines = source.lines();
    let line_idx = (line as usize).min(lines.len_lines().saturating_sub(1));
    lines
        .line_column_to_byte(line_idx, utf16_col as usize)
        .unwrap_or_else(|| lines.len_bytes())
}

fn byte_to_utf16_line_col(source: &Source, byte_offset: usize) -> (u32, u32) {
    let lines = source.lines();
    let clamped = byte_offset.min(lines.len_bytes());
    let line = lines.byte_to_line(clamped).unwrap_or(0);
    let col = lines.byte_to_column(clamped).unwrap_or(0);
    (line as u32, col as u32)
}

#[derive(Debug, Clone)]
struct HoveredTypstToken {
    rule_token: Option<String>,
    symbol_token: String,
    bare_name: String,
    has_hash_prefix: bool,
    is_named_arg_label: bool,
}

fn is_typst_hover_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

fn extract_hovered_typst_token(text: &str, byte_offset: usize) -> Option<HoveredTypstToken> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut idx = byte_offset.min(bytes.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    // Allow hovering directly on the leading `#` of `#figure(...)`.
    if bytes.get(idx) == Some(&b'#')
        && bytes
            .get(idx + 1)
            .is_some_and(|b| is_typst_hover_ident_byte(*b))
    {
        idx += 1;
    }

    let mut start = idx;
    while start > 0 && is_typst_hover_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = idx;
    while end < bytes.len() && is_typst_hover_ident_byte(bytes[end]) {
        end += 1;
    }
    while start < end && bytes[start] == b'.' {
        start += 1;
    }
    while end > start && bytes[end - 1] == b'.' {
        end -= 1;
    }
    if start >= end {
        return None;
    }

    let bare = &text[start..end];
    let has_hash_prefix = start > 0 && bytes[start - 1] == b'#';
    let symbol_token = if has_hash_prefix {
        format!("#{bare}")
    } else {
        bare.to_owned()
    };

    // Detect `#set <rule>` / `set <rule>` or `#show <rule>` / `show <rule>` surrounding the token.
    let mut rule_token = None;
    if !has_hash_prefix {
        let before = &text[..start];
        let trimmed_before = before.trim_end_matches([' ', '\t']);
        if trimmed_before.len() < before.len() {
            for (kw, canonical) in [
                ("#set", "#set"),
                ("set", "#set"),
                ("#show", "#show"),
                ("show", "#show"),
            ] {
                if let Some(prefix_rest) = trimmed_before.strip_suffix(kw) {
                    let boundary_ok = prefix_rest.is_empty()
                        || !prefix_rest
                            .as_bytes()
                            .last()
                            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
                    if boundary_ok {
                        rule_token = Some(format!("{canonical} {bare}"));
                        break;
                    }
                }
            }
        }
    } else if bare == "set" || bare == "show" {
        let after = &text[end..];
        let trimmed_after = after.trim_start_matches([' ', '\t']);
        if trimmed_after.len() < after.len() {
            let next_len = trimmed_after
                .as_bytes()
                .iter()
                .take_while(|b| is_typst_hover_ident_byte(**b))
                .count();
            let next_word = trimmed_after[..next_len].trim_matches('.');
            if !next_word.is_empty() {
                rule_token = Some(format!("#{bare} {next_word}"));
            }
        }
    }

    // Named argument labels like `align: left` inside `#table(align: left)` should defer to
    // `typst_ide`'s parameter docs rather than resolving to `#align(...)`.
    let after_trimmed = text[end..].trim_start_matches([' ', '\t']);
    let is_named_arg_label = !has_hash_prefix
        && rule_token.is_none()
        && after_trimmed.starts_with(':')
        && !after_trimmed.starts_with("::");

    Some(HoveredTypstToken {
        rule_token,
        symbol_token,
        bare_name: bare.to_owned(),
        has_hash_prefix,
        is_named_arg_label,
    })
}

fn build_lsp_hover_info(markdown: String, line: u32) -> LspHoverInfo {
    let contents = hover_markdown_to_plain_text(&markdown);
    LspHoverInfo {
        contents,
        markdown,
        periscope_svg_uri: None,
        range_start_line: Some(line),
        range_end_line: Some(line),
    }
}

fn find_hover_leaf<'a>(root: &'a LinkedNode<'a>, byte_offset: usize) -> Option<LinkedNode<'a>> {
    let leaf = root
        .leaf_at(byte_offset, Side::After)
        .filter(|n| !n.kind().is_trivia())
        .or_else(|| {
            root.leaf_at(byte_offset, Side::Before)
                .filter(|n| !n.kind().is_trivia())
        })?;
    if leaf.kind() == SyntaxKind::Hash
        && let Some(next) = root
            .leaf_at(leaf.range().end, Side::After)
            .filter(|n| !n.kind().is_trivia())
    {
        return Some(next);
    }
    Some(leaf)
}

fn is_in_math_context(node: &LinkedNode<'_>) -> bool {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if n.kind() == SyntaxKind::Equation {
            return true;
        }
        cur = n.parent();
    }
    false
}

fn resolve_expr_value_with_fallback(
    world: &EcclesiaTypstWorld,
    node: &LinkedNode<'_>,
) -> Option<Value> {
    let traced = typst_ide::analyze_expr(world, node);
    if let [(first, _), rest @ ..] = traced.as_slice()
        && rest.iter().all(|(v, _)| v == first)
    {
        return Some(first.clone());
    }
    if let Some((first, _)) = traced.first() {
        return Some(first.clone());
    }

    let expr_node = if let Some(parent) = node.parent()
        && matches!(
            parent.kind(),
            SyntaxKind::FieldAccess | SyntaxKind::MathFieldAccess
        )
        && node.index() > 0
    {
        parent
    } else {
        node
    };

    let lib = world.library();
    let primary_scope = if is_in_math_context(expr_node) {
        lib.math.scope()
    } else {
        lib.global.scope()
    };

    match expr_node.cast::<ast::Expr>()? {
        ast::Expr::Ident(ident) => primary_scope
            .get(&ident)
            .or_else(|| lib.global.scope().get(&ident))
            .map(|b| b.read().clone()),
        ast::Expr::MathIdent(ident) => lib
            .math
            .scope()
            .get(&ident)
            .or_else(|| lib.global.scope().get(&ident))
            .map(|b| b.read().clone()),
        ast::Expr::FieldAccess(access) => {
            let target_node = expr_node.find(access.target().span())?;
            let target_val = resolve_expr_value_with_fallback(world, &target_node)?;
            let field = access.field();
            target_val
                .scope()
                .and_then(|s| s.get(&field))
                .map(|b| b.read().clone())
                .or_else(|| {
                    target_val
                        .ty()
                        .scope()
                        .get(&field)
                        .map(|b| b.read().clone())
                })
                .or_else(|| target_val.field(&field, ()).ok())
        }
        ast::Expr::MathFieldAccess(access) => {
            let target_node = expr_node.find(access.target().span())?;
            let target_val = resolve_expr_value_with_fallback(world, &target_node)?;
            let field = access.field();
            target_val
                .scope()
                .and_then(|s| s.get(&field))
                .map(|b| b.read().clone())
                .or_else(|| {
                    target_val
                        .ty()
                        .scope()
                        .get(&field)
                        .map(|b| b.read().clone())
                })
                .or_else(|| target_val.field(&field, ()).ok())
        }
        _ => None,
    }
}

fn callee_func_from_args_node(
    world: &EcclesiaTypstWorld,
    args_node: &LinkedNode<'_>,
) -> Option<Func> {
    if !matches!(args_node.kind(), SyntaxKind::Args | SyntaxKind::MathArgs) {
        return None;
    }
    let call_node = args_node.parent()?;
    let callee_span = match call_node.cast::<ast::Expr>()? {
        ast::Expr::FuncCall(call) => call.callee().span(),
        ast::Expr::MathCall(call) => call.callee().span(),
        ast::Expr::SetRule(set) => set.target().span(),
        _ => return None,
    };
    let callee = call_node.find(callee_span)?;
    resolve_expr_value_with_fallback(world, &callee)?
        .cast::<Func>()
        .ok()
}

fn reflect_hover_markdown_at_offset(
    world: &EcclesiaTypstWorld,
    doc: Option<&PagedDocument>,
    source: &Source,
    source_text: &str,
    byte_offset: usize,
) -> Option<String> {
    let root = LinkedNode::new(source.root());
    let leaf = find_hover_leaf(&root, byte_offset)?;

    // 1. Named argument key (`paper: "a4"`) or named string enum value (`"a4"`).
    if let Some(parent) = leaf.parent()
        && let Some(named) = parent.cast::<ast::Named>()
        && let Some(grand) = parent.parent()
        && let Some(func) = callee_func_from_args_node(world, grand)
    {
        if leaf.index() == 0
            && let Some(ident) = leaf.cast::<ast::Ident>()
            && let Some(md) = format_param_hover_markdown(&func, &ident)
        {
            return Some(md);
        }
        if let Some(string) = leaf.cast::<ast::Str>()
            && let Some(md) = format_param_value_hover_markdown(&func, &named.name(), &string.get())
        {
            return Some(md);
        }
    }

    // 1b. Positional string enum argument (e.g. `#set page("us-letter")`).
    if let Some(string) = leaf.cast::<ast::Str>()
        && let Some(parent) = leaf.parent()
        && let Some(func) = callee_func_from_args_node(world, parent)
    {
        let raw_val = string.get();
        for param in func.params() {
            if let Some(native) = param.to_native()
                && let Some(md) = format_param_value_hover_markdown(&func, native.name, &raw_val)
            {
                return Some(md);
            }
        }
    }

    // 2. General expression / symbol reflection via `typst_ide::analyze_expr` + `definition`.
    let mut ancestor = &leaf;
    while !ancestor.is::<ast::Expr>() {
        ancestor = ancestor.parent()?;
    }
    let expr = ancestor.cast::<ast::Expr>()?;
    let analyzable = expr.hash()
        || matches!(
            expr,
            ast::Expr::MathIdent(_) | ast::Expr::MathFieldAccess(_) | ast::Expr::MathCall(_)
        );
    if !analyzable || expr.is_literal() {
        return None;
    }

    // Determine whether this identifier refers to a user-defined binding with tidy docs.
    let def = typst_ide::definition(world, doc, source, leaf.offset(), Side::After)
        .or_else(|| typst_ide::definition(world, doc, source, leaf.offset(), Side::Before));
    if matches!(def, Some(Definition::Span(_)))
        && let Some(ident) = leaf.cast::<ast::Ident>()
        && extract_tidy_doc_comment(source_text, &ident).is_some()
    {
        return None;
    }

    // Resolve value via `analyze_expr`, then `Definition::Std`, then static scope fallback
    // (skipping global scope fallback if shadowed by a user definition).
    let traced = typst_ide::analyze_expr(world, ancestor);
    let value = if let [(first, _), rest @ ..] = traced.as_slice()
        && rest.iter().all(|(v, _)| v == first)
    {
        Some(first.clone())
    } else if let Some((first, _)) = traced.first() {
        Some(first.clone())
    } else if let Some(Definition::Std(std_val)) = def {
        Some(std_val)
    } else if !matches!(def, Some(Definition::Span(_))) {
        resolve_expr_value_with_fallback(world, ancestor)
    } else {
        None
    }?;

    // Compute qualified display name for symbols (`sym.alpha`, `pi.alt`, etc.).
    let display_range = if let Some(parent) = ancestor.parent()
        && matches!(
            parent.kind(),
            SyntaxKind::FieldAccess | SyntaxKind::MathFieldAccess
        )
        && ancestor.index() > 0
    {
        parent.range()
    } else {
        ancestor.range()
    };
    let display_name = source_text
        .get(display_range)
        .unwrap_or_default()
        .trim()
        .to_owned();

    match value {
        Value::Func(func)
            if func.docs().is_some() || func.params().any(|p| p.to_native().is_some()) =>
        {
            Some(format_func_hover_markdown(&func))
        }
        Value::Type(ty) => Some(format_type_hover_markdown(ty)),
        Value::Module(module) => Some(format_module_hover_markdown(&module)),
        Value::Symbol(sym) => Some(format_symbol_hover_markdown(&sym, &display_name)),
        _ => None,
    }
}

fn hover_markdown_to_plain_text(markdown: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw in markdown.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed == "---" {
            continue;
        }
        let cleaned = trimmed.replace("**", "").replace('`', "");
        if cleaned.is_empty() {
            if lines.last().is_some_and(|l| !l.is_empty()) {
                lines.push(String::new());
            }
        } else {
            lines.push(cleaned);
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

/// Projects a compiled Typst [`HtmlDocument`] DOM into clean Markdown for native NSH `TextView`
/// live HTML preview rendering (headings, paragraphs, lists, links, emphasis, code, tables, math).
#[must_use]
pub fn html_document_to_preview_markdown(doc: &HtmlDocument) -> String {
    let mut out = String::new();
    render_html_elem_to_md(doc.root(), &mut out, 0);
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "_Empty HTML document_".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn render_html_elem_to_md(elem: &HtmlElement, out: &mut String, list_depth: usize) {
    let tag = elem.tag.resolve();
    let tag_name = tag.as_str();
    match tag_name {
        "head" | "meta" | "style" | "script" | "title" => {}
        "html" | "body" | "main" | "article" | "section" | "div" | "header" | "footer" | "nav" => {
            for child in &elem.children {
                render_html_node_to_md(child, out, list_depth);
            }
            if !out.ends_with("\n\n") && !out.is_empty() {
                out.push('\n');
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = tag_name[1..].parse::<usize>().unwrap_or(1).clamp(1, 6);
            ensure_blank_line(out);
            for _ in 0..level {
                out.push('#');
            }
            out.push(' ');
            render_html_children_inline(&elem.children, out);
            out.push_str("\n\n");
        }
        "p" => {
            ensure_blank_line(out);
            render_html_children_inline(&elem.children, out);
            out.push_str("\n\n");
        }
        "strong" | "b" => {
            out.push_str("**");
            render_html_children_inline(&elem.children, out);
            out.push_str("**");
        }
        "em" | "i" => {
            out.push('*');
            render_html_children_inline(&elem.children, out);
            out.push('*');
        }
        "del" | "s" => {
            out.push_str("~~");
            render_html_children_inline(&elem.children, out);
            out.push_str("~~");
        }
        "code" => {
            let mut inner = String::new();
            render_html_children_inline(&elem.children, &mut inner);
            out.push('`');
            out.push_str(&inner);
            out.push('`');
        }
        "pre" => {
            ensure_blank_line(out);
            out.push_str("```\n");
            let mut inner = String::new();
            collect_plain_text(&elem.children, &mut inner);
            out.push_str(inner.trim_end());
            out.push_str("\n```\n\n");
        }
        "blockquote" => {
            ensure_blank_line(out);
            let mut inner = String::new();
            for child in &elem.children {
                render_html_node_to_md(child, &mut inner, list_depth);
            }
            for line in inner.trim().lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
            out.push('\n');
        }
        "ul" => {
            if list_depth == 0 {
                ensure_blank_line(out);
            }
            for child in &elem.children {
                if let HtmlNode::Element(li) = child
                    && li.tag.resolve().as_str() == "li"
                {
                    for _ in 0..list_depth {
                        out.push_str("  ");
                    }
                    out.push_str("- ");
                    render_html_children_inline(&li.children, out);
                    out.push('\n');
                }
            }
            if list_depth == 0 {
                out.push('\n');
            }
        }
        "ol" => {
            if list_depth == 0 {
                ensure_blank_line(out);
            }
            let mut idx = 1usize;
            for child in &elem.children {
                if let HtmlNode::Element(li) = child
                    && li.tag.resolve().as_str() == "li"
                {
                    for _ in 0..list_depth {
                        out.push_str("  ");
                    }
                    out.push_str(&format!("{idx}. "));
                    render_html_children_inline(&li.children, out);
                    out.push('\n');
                    idx += 1;
                }
            }
            if list_depth == 0 {
                out.push('\n');
            }
        }
        "a" => {
            let href = elem
                .attrs
                .0
                .iter()
                .find(|(k, _)| k.resolve().as_str() == "href")
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            let mut label = String::new();
            render_html_children_inline(&elem.children, &mut label);
            if href.is_empty() {
                out.push_str(&label);
            } else {
                out.push('[');
                out.push_str(if label.is_empty() { href } else { &label });
                out.push_str("](");
                out.push_str(href);
                out.push(')');
            }
        }
        "br" => out.push_str("  \n"),
        "hr" => {
            ensure_blank_line(out);
            out.push_str("---\n\n");
        }
        "table" => {
            ensure_blank_line(out);
            let mut rows: Vec<Vec<String>> = Vec::new();
            collect_html_table_rows(&elem.children, &mut rows);
            if let Some(first) = rows.first() {
                let cols = first.len().max(1);
                out.push('|');
                for cell in first {
                    out.push(' ');
                    out.push_str(cell.trim());
                    out.push_str(" |");
                }
                out.push('\n');
                out.push('|');
                for _ in 0..cols {
                    out.push_str(" --- |");
                }
                out.push('\n');
                for row in rows.iter().skip(1) {
                    out.push('|');
                    for c in 0..cols {
                        out.push(' ');
                        out.push_str(row.get(c).map(String::as_str).unwrap_or("").trim());
                        out.push_str(" |");
                    }
                    out.push('\n');
                }
                out.push('\n');
            }
        }
        _ => {
            for child in &elem.children {
                render_html_node_to_md(child, out, list_depth);
            }
        }
    }
}

fn render_html_node_to_md(node: &HtmlNode, out: &mut String, list_depth: usize) {
    match node {
        HtmlNode::Tag(_) => {}
        HtmlNode::Text(t, _) => out.push_str(t.as_str()),
        HtmlNode::Element(el) => render_html_elem_to_md(el, out, list_depth),
        HtmlNode::Frame(_) => out.push_str(" `[Embedded Vector Frame]` "),
    }
}

fn render_html_children_inline(children: &[HtmlNode], out: &mut String) {
    for child in children {
        match child {
            HtmlNode::Tag(_) => {}
            HtmlNode::Text(t, _) => out.push_str(t.as_str()),
            HtmlNode::Element(el) => render_html_elem_to_md(el, out, 1),
            HtmlNode::Frame(_) => out.push_str("`[Vector]`"),
        }
    }
}

fn collect_plain_text(children: &[HtmlNode], out: &mut String) {
    for child in children {
        match child {
            HtmlNode::Tag(_) | HtmlNode::Frame(_) => {}
            HtmlNode::Text(t, _) => out.push_str(t.as_str()),
            HtmlNode::Element(el) => collect_plain_text(&el.children, out),
        }
    }
}

fn collect_html_table_rows(children: &[HtmlNode], rows: &mut Vec<Vec<String>>) {
    for child in children {
        if let HtmlNode::Element(el) = child {
            let tag = el.tag.resolve();
            match tag.as_str() {
                "tr" => {
                    let mut cells = Vec::new();
                    for cell in &el.children {
                        if let HtmlNode::Element(cell_el) = cell {
                            let ctag = cell_el.tag.resolve();
                            if ctag.as_str() == "td" || ctag.as_str() == "th" {
                                let mut text = String::new();
                                render_html_children_inline(&cell_el.children, &mut text);
                                cells.push(text.replace('\n', " "));
                            }
                        }
                    }
                    if !cells.is_empty() {
                        rows.push(cells);
                    }
                }
                "thead" | "tbody" | "tfoot" => collect_html_table_rows(&el.children, rows),
                _ => {}
            }
        }
    }
}

fn ensure_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    if !out.ends_with('\n') {
        out.push_str("\n\n");
    } else if !out.ends_with("\n\n") {
        out.push('\n');
    }
}

/// Converts a [`PreviewLinkHotspot`] bounding box into a normalized [`PageRect`].
#[must_use]
pub fn link_hotspot_page_rect(h: &PreviewLinkHotspot) -> PageRect {
    PageRect {
        page: h.page_index,
        x: h.x_pt,
        y: h.y_pt,
        width: h.w_pt,
        height: h.h_pt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_process_engine_compiles_links_text_layers_zoom_exact_html_and_ide_hover() {
        let dir = std::env::temp_dir().join(format!("ecclesia_inproc_unit_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("paper.typ");

        let source = concat!(
            "#let answer = 21 + 21\n",
            "= Introduction <intro>\n",
            "Computed value is #answer and visit #link(\"https://typst.app\")[Typst Site].\n",
            "#pagebreak()\n",
            "= Methods <methods>\n",
            "Back to #link(<intro>)[Introduction].\n",
        );
        fs::write(&entry, source).expect("write paper.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged(&dir, &entry, source, 2.0, false);
        assert!(
            out.succeeded,
            "expected clean in-process compile: {:?}",
            out.diagnostics
        );
        assert_eq!(out.pages.len(), 2, "expected 2 rendered pages");
        assert!(
            out.pages[0].is_rgba(),
            "expected direct in-memory RGBA buffer"
        );
        assert!(
            out.pages[0].svg_path.is_none(),
            "expected zero temp PNG files on disk"
        );
        let buf0 = out.pages[0]
            .rgba_buffer
            .as_ref()
            .expect("page 0 RGBA buffer");
        assert_eq!(buf0.pixels.len(), (buf0.width * buf0.height * 4) as usize);

        // Verify clickable external AND internal links extracted directly from frames!
        assert!(
            out.links.iter().any(|l| matches!(
                &l.target,
                PreviewLinkTarget::ExternalUrl(u) if u == "https://typst.app"
            )),
            "expected external link hotspot, got: {:?}",
            out.links
        );
        assert!(
            out.links.iter().any(|l| matches!(
                l.target,
                PreviewLinkTarget::InternalPage { page_index: 0, .. }
            ) && l.page_index == 1),
            "expected internal jump link from page 2 to page 1, got: {:?}",
            out.links
        );

        // Verify native text layer extraction (zero PDF round-trip).
        assert_eq!(out.text_layers.len(), 2);
        let p0_text: String = out.text_layers[0]
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            p0_text.contains("42") && p0_text.contains("Introduction"),
            "expected evaluated text in page 0 text layer, got: {p0_text}"
        );

        // Verify Zoom-Exact On-Demand Rendering (3.0x produces ~1.5x larger dimensions than 2.0x).
        let p0_zoomed = session
            .render_page_at_scale(0, 3.0, false)
            .expect("zoom-exact 3.0x page");
        assert!(
            p0_zoomed.width_px > out.pages[0].width_px + 100,
            "3.0x width {} should exceed 2.0x width {}",
            p0_zoomed.width_px,
            out.pages[0].width_px
        );

        // Verify offline `typst-ide` live evaluated expression value on hover (`#answer` -> `42`).
        let col_of_answer = "Computed value is #answer".find("answer").unwrap() as u32 + 1;
        let hover = session
            .ide_hover_tooltip(2, col_of_answer)
            .expect("expected live evaluated hover tooltip for #answer");
        assert!(
            hover.contents.contains("42"),
            "expected live evaluated value 42 on hover, got: {:?}",
            hover
        );

        // Verify offline `typst-ide` bidirectional cursor -> preview jump.
        let preview_jump = session.ide_jump_from_cursor(1, 5);
        assert!(
            preview_jump.is_some_and(|j| j.page_index == 0),
            "expected cursor on heading 1 to jump to page 0: {preview_jump:?}"
        );

        // Verify live HTML preview compilation (`HtmlDocument` + Markdown projection).
        let html_out = session
            .compile_html(&dir, &entry, source)
            .expect("expected HTML compilation");
        assert!(html_out.html_source.contains("<!DOCTYPE html>"));
        assert!(html_out.html_source.contains("https://typst.app"));
        assert!(html_out.preview_markdown.contains("# Introduction"));
        assert!(html_out.preview_markdown.contains("42"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_process_engine_reports_diagnostics_with_line_and_column_on_error() {
        let dir = std::env::temp_dir().join(format!("ecclesia_inproc_err_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("broken.typ");
        let broken = "= Hello\n#unknown_fn_xyz(123)\n";
        fs::write(&entry, broken).expect("write broken.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged(&dir, &entry, broken, 2.0, false);
        assert!(!out.succeeded);
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Error
                    && d.span.as_ref().is_some_and(|s| s.line == 2)),
            "expected line 2 diagnostic, got: {:?}",
            out.diagnostics
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_process_engine_eagerly_renders_initial_pages_and_lazily_rasterizes_large_doc() {
        let dir = std::env::temp_dir().join(format!("ecclesia_inproc_lazy_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("thesis.typ");

        let mut source = String::from("#set page(paper: \"a4\")\n");
        for i in 1..=20 {
            source.push_str(&format!("= Chapter {i}\nBody paragraph for chapter {i}.\n"));
            if i < 20 {
                source.push_str("#pagebreak()\n");
            }
        }
        fs::write(&entry, &source).expect("write thesis.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged(&dir, &entry, &source, 2.0, false);
        assert!(
            out.succeeded,
            "expected clean compile: {:?}",
            out.diagnostics
        );
        assert_eq!(out.pages.len(), 20);
        // First INITIAL_EAGER_PAGES pages are immediately rendered PNGs on disk.
        for (idx, page) in out.pages.iter().enumerate().take(INITIAL_EAGER_PAGES) {
            assert!(
                page.is_rendered(),
                "expected eager page {idx} to be rendered"
            );
        }
        // Off-screen pages are exact-dimension lazy placeholders until scrolled into view.
        assert!(!out.pages[19].is_rendered());
        assert!(out.pages[19].width_pt() > 500.0);
        assert!(out.pages[19].height_pt() > 700.0);

        // Lazy on-demand rasterization of page 19 succeeds directly from cached PagedDocument.
        let p19 = session
            .render_page_at_scale(19, 2.0, false)
            .expect("lazy render page 19");
        assert!(p19.is_rendered());
        assert!(p19.is_rgba());
        assert!(p19.svg_path.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_process_engine_resolves_parent_imports_within_workspace_root() {
        let dir =
            std::env::temp_dir().join(format!("ecclesia_inproc_subdir_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sub = dir.join("chapters");
        fs::create_dir_all(&sub).expect("create chapters dir");
        fs::write(
            dir.join("defs.typ"),
            "#let project_title = \"Ecclesia Thesis\"\n",
        )
        .expect("write defs.typ");
        let entry = sub.join("ch1.typ");
        let source = "#import \"../defs.typ\": project_title\n= #project_title\n";
        fs::write(&entry, source).expect("write ch1.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged(&dir, &entry, source, 2.0, false);
        assert!(
            out.succeeded,
            "expected parent import inside workspace_root to succeed: {:?}",
            out.diagnostics
        );
        assert_eq!(out.pages.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn incremental_edit_reuses_unchanged_page_rgba_buffer_zero_copy() {
        let dir =
            std::env::temp_dir().join(format!("ecclesia_inproc_reuse_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("doc.typ");

        let v1 = "= Page One\nStable intro text.\n#pagebreak()\n= Page Two\nDraft v1.\n";
        fs::write(&entry, v1).expect("write doc v1");

        let session = InProcessTypstSession::new();
        let out1 = session.compile_paged(&dir, &entry, v1, 2.0, false);
        assert!(out1.succeeded, "v1 failed: {:?}", out1.diagnostics);
        assert_eq!(out1.pages.len(), 2);
        let p1_v1 = out1.pages[0]
            .rgba_buffer
            .clone()
            .expect("page 1 RGBA buffer on v1");
        let p2_v1 = out1.pages[1]
            .rgba_buffer
            .clone()
            .expect("page 2 RGBA buffer on v1");
        assert!(out1.pages[0].svg_path.is_none());
        assert!(out1.pages[1].svg_path.is_none());

        // Edit ONLY Page 2: Page 1 must reuse its EXACT Arc<[u8]> pointer & content_hash with zero re-render!
        let v2 = "= Page One\nStable intro text.\n#pagebreak()\n= Page Two\nUpdated draft v2!\n";
        let out2 = session.compile_paged(&dir, &entry, v2, 2.0, false);
        assert!(out2.succeeded, "v2 failed: {:?}", out2.diagnostics);
        assert_eq!(out2.pages.len(), 2);
        let p1_v2 = out2.pages[0]
            .rgba_buffer
            .clone()
            .expect("page 1 RGBA buffer on v2");
        let p2_v2 = out2.pages[1]
            .rgba_buffer
            .clone()
            .expect("page 2 RGBA buffer on v2");
        assert_eq!(
            p1_v1.content_hash, p1_v2.content_hash,
            "unchanged page 1 must preserve content_hash"
        );
        assert!(
            Arc::ptr_eq(&p1_v1.pixels, &p1_v2.pixels),
            "unchanged page 1 should reuse exact Arc<[u8]> pixel buffer with zero copy"
        );
        assert_ne!(
            p2_v1.content_hash, p2_v2.content_hash,
            "edited page 2 must produce a new content_hash"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn interactive_fast_compile_caps_eager_pages_and_serializes_concurrent_calls() {
        let dir = std::env::temp_dir().join(format!("ecclesia_inproc_fast_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("fast.typ");

        let src = "= P1\nAlpha\n#pagebreak()\n= P2\nBeta\n#pagebreak()\n= P3\nGamma\n#pagebreak()\n= P4\nDelta\n";
        fs::write(&entry, src).expect("write fast.typ");

        let session = Arc::new(InProcessTypstSession::new());
        let out = session.compile_paged_with_options(&dir, &entry, src, 1.35, false, 0, 2);
        assert!(out.succeeded, "fast compile failed: {:?}", out.diagnostics);
        assert_eq!(out.pages.len(), 4);
        assert_eq!(
            out.pages.iter().filter(|p| p.is_rendered()).count(),
            2,
            "interactive fast compile should eagerly render at most 2 pages around priority_page"
        );

        // Concurrent edits on the same session must serialize cleanly via `compile_lock` without
        // dropping the warm world or failing.
        let s1 = Arc::clone(&session);
        let s2 = Arc::clone(&session);
        let d1 = dir.clone();
        let d2 = dir.clone();
        let e1 = entry.clone();
        let e2 = entry.clone();
        let t1 = std::thread::spawn(move || {
            s1.compile_paged_with_options(
                &d1,
                &e1,
                "= P1\nEdited A\n#pagebreak()\n= P2\nBeta\n",
                1.35,
                false,
                0,
                2,
            )
        });
        let t2 = std::thread::spawn(move || {
            s2.compile_paged_with_options(
                &d2,
                &e2,
                "= P1\nEdited B\n#pagebreak()\n= P2\nBeta\n",
                1.35,
                false,
                0,
                2,
            )
        });
        let r1 = t1.join().expect("thread 1 completed");
        let r2 = t2.join().expect("thread 2 completed");
        assert!(r1.succeeded && r1.pages.len() == 2);
        assert!(r2.succeeded && r2.pages.len() == 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fast_compile_preserves_already_rendered_unchanged_pages_and_parallel_batch_renders() {
        let dir =
            std::env::temp_dir().join(format!("ecclesia_inproc_preserve_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("preserve.typ");

        let v1 = "= P1\nIntro\n#pagebreak()\n= P2\nMiddle\n#pagebreak()\n= P3\nStable conclusion\n";
        fs::write(&entry, v1).expect("write preserve.typ");

        let session = InProcessTypstSession::new();
        let out1 = session.compile_paged(&dir, &entry, v1, 2.5, false);
        assert!(out1.succeeded && out1.pages.len() == 3);
        let p3_v1 = out1.pages[2]
            .rgba_buffer
            .clone()
            .expect("page 3 rendered at 2.5x");

        // Fast typing edit on Page 1 at lower scale (1.35x) with eager budget 2 must NOT discard
        // Page 3 back into an unrendered placeholder — it must keep Page 3's crisp RGBA buffer!
        let v2 = "= P1\nIntro edited\n#pagebreak()\n= P2\nMiddle\n#pagebreak()\n= P3\nStable conclusion\n";
        let out2 = session.compile_paged_with_options(&dir, &entry, v2, 1.35, false, 0, 2);
        assert!(out2.succeeded && out2.pages.len() == 3);
        assert!(
            out2.pages[2].is_rendered(),
            "unchanged page 3 must never regress to an unrendered placeholder"
        );
        let p3_v2 = out2.pages[2]
            .rgba_buffer
            .clone()
            .expect("page 3 RGBA preserved");
        assert!(
            Arc::ptr_eq(&p3_v1.pixels, &p3_v2.pixels),
            "unchanged page 3 must keep its sharper cached RGBA buffer in O(1)"
        );

        // Parallel batch render across multiple pages returns every requested page rendered.
        let batch = session.render_pages_at_scale(&[0, 1, 2], 2.0, false);
        assert_eq!(batch.len(), 3);
        assert!(batch.iter().all(RenderedTypstPage::is_rendered));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ide_hover_enriches_builtin_functions_and_user_tidy_doc_comments() {
        let dir =
            std::env::temp_dir().join(format!("ecclesia_inproc_rich_hover_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("rich_hover.typ");

        let source = concat!(
            "#set page(paper: \"a4\", margin: 2cm)\n",
            "/// Draws a styled theorem callout box.\n",
            "/// - title (content): Callout heading\n",
            "/// - body (content): Callout body text\n",
            "#let callout(title: [Note], body) = block[*#title* #body]\n",
            "#figure(rect(width: 2cm, height: 1cm), caption: [Sample])\n",
            "#callout(title: [Theorem])[Every finite graph has even degree sum.]\n",
            "#page(paper: \"us-letter\")[Second page]\n",
        );
        fs::write(&entry, source).expect("write rich_hover.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged(&dir, &entry, source, 2.0, false);
        assert!(
            out.succeeded,
            "expected clean compile: {:?}",
            out.diagnostics
        );

        // 1. Built-in `#figure` produces full Typst 0.15.1 reflected signature, description,
        //    per-parameter sections, type unions, links, and runnable examples.
        let fig_hover = session
            .ide_hover_tooltip(5, 3)
            .expect("expected rich hover for #figure");
        assert!(
            fig_hover.markdown.contains("```typst\n#figure("),
            "expected fenced #figure signature, got:\n{}",
            fig_hover.markdown
        );
        assert!(
            fig_hover.markdown.contains("## caption (named)"),
            "expected caption parameter section for #figure, got:\n{}",
            fig_hover.markdown
        );
        assert!(
            fig_hover.markdown.contains("**type:**"),
            "expected typed parameter breakdown for #figure, got:\n{}",
            fig_hover.markdown
        );
        assert!(
            fig_hover.markdown.contains("typst-doc://figure.caption"),
            "expected clickable typst-doc:// scope link for #figure, got:\n{}",
            fig_hover.markdown
        );
        assert!(!fig_hover.markdown.contains('\u{2014}'));
        assert!(!fig_hover.markdown.contains('\u{00b7}'));

        // 2. Built-in `#set page` / `#page` produces full reflected `page` documentation with
        //    all parameters (`paper`, `margin`, `bleed`, etc.) and runnable examples.
        let set_page_hover = session
            .ide_hover_tooltip(0, 6)
            .expect("expected rich hover for #set page");
        assert!(
            set_page_hover.markdown.contains("```typst\n#page("),
            "expected #page signature, got:\n{}",
            set_page_hover.markdown
        );
        assert!(set_page_hover.markdown.contains("## paper (named)"));
        assert!(set_page_hover.markdown.contains("\"a4\""));
        assert!(set_page_hover.markdown.contains("## margin (named)"));

        let page_hover = session
            .ide_hover_tooltip(7, 2)
            .expect("expected rich hover for #page");
        assert!(
            page_hover.markdown.contains("```typst\n#page("),
            "expected #page to resolve to reflected page docs, got:\n{}",
            page_hover.markdown
        );

        // 2b. Named parameter key (`paper:`) and string enum value (`"a4"`) hover directly!
        let col_paper = "#set page(paper: \"a4\", margin: 2cm)"
            .find("paper")
            .unwrap() as u32
            + 1;
        let paper_param_hover = session
            .ide_hover_tooltip(0, col_paper)
            .expect("expected hover on `paper` named parameter");
        assert!(
            paper_param_hover.markdown.contains("## paper (named)"),
            "expected paper param heading, got:\n{}",
            paper_param_hover.markdown
        );
        assert!(
            paper_param_hover
                .markdown
                .contains("Parameter of [`page`](typst-doc://page)")
        );

        let col_a4 = "#set page(paper: \"a4\", margin: 2cm)"
            .find("\"a4\"")
            .unwrap() as u32
            + 1;
        let a4_val_hover = session
            .ide_hover_tooltip(0, col_a4)
            .expect("expected hover on `\"a4\"` string enum value");
        assert!(
            a4_val_hover.markdown.contains("210.0"),
            "expected A4 paper dimensions in hover, got:\n{}",
            a4_val_hover.markdown
        );
        assert!(a4_val_hover.markdown.contains("typst-doc://page.paper"));

        // 3. User `#let` function with `///` tidy comments returns signature + tidy docs on call site.
        let tidy_hover = session
            .ide_hover_tooltip(6, 3)
            .expect("expected tidy doc hover for #callout");
        assert!(
            tidy_hover
                .markdown
                .contains("#let callout(title: [Note], body)"),
            "expected user function signature, got:\n{}",
            tidy_hover.markdown
        );
        assert!(
            tidy_hover
                .markdown
                .contains("Draws a styled theorem callout box."),
            "expected tidy doc description, got:\n{}",
            tidy_hover.markdown
        );
        assert!(
            tidy_hover
                .markdown
                .contains("- title (content): Callout heading"),
            "expected tidy doc parameter line, got:\n{}",
            tidy_hover.markdown
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ide_hover_reflects_types_modules_symbols_methods_and_positional_enums() {
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_inproc_reflect_kinds_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("reflect_kinds.typ");

        let source = concat!(
            "#set page(\"us-letter\")\n",
            "#let _t = int\n",
            "#let _m = calc.sin(0)\n",
            "#let _s = sym.alpha\n",
            "$pi + pi.alt$\n",
            "#table(columns: 2, table.cell[A], [B])\n",
        );
        fs::write(&entry, source).expect("write reflect_kinds.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged(&dir, &entry, source, 2.0, false);
        assert!(
            out.succeeded,
            "expected clean compile: {:?}",
            out.diagnostics
        );

        // Positional paper size enum string in `#set page("us-letter")`.
        let col_letter = "#set page(\"us-letter\")".find("us-letter").unwrap() as u32 + 1;
        let letter_hover = session
            .ide_hover_tooltip(0, col_letter)
            .expect("expected hover for positional \"us-letter\"");
        assert!(
            letter_hover.markdown.contains("typst-doc://page.paper"),
            "expected page.paper reference, got:\n{}",
            letter_hover.markdown
        );

        // Built-in Type (`int`).
        let col_int = "#let _t = int".find("int").unwrap() as u32 + 1;
        let int_hover = session
            .ide_hover_tooltip(1, col_int)
            .expect("expected hover for Type `int`");
        assert!(
            int_hover.markdown.contains("type int"),
            "expected type int header, got:\n{}",
            int_hover.markdown
        );

        // Built-in Module (`calc`) and module function (`calc.sin`).
        let col_calc = "#let _m = calc.sin(0)".find("calc").unwrap() as u32 + 1;
        let calc_hover = session
            .ide_hover_tooltip(2, col_calc)
            .expect("expected hover for Module `calc`");
        assert!(
            calc_hover.markdown.contains("module calc"),
            "expected module calc header, got:\n{}",
            calc_hover.markdown
        );

        let col_sin = "#let _m = calc.sin(0)".find("sin").unwrap() as u32 + 1;
        let sin_hover = session
            .ide_hover_tooltip(2, col_sin)
            .expect("expected hover for Func `calc.sin`");
        assert!(
            sin_hover.markdown.contains("#sin("),
            "expected #sin signature, got:\n{}",
            sin_hover.markdown
        );

        // Built-in Symbol (`sym.alpha` and math `$pi.alt$`).
        let col_alpha = "#let _s = sym.alpha".find("alpha").unwrap() as u32 + 1;
        let alpha_hover = session
            .ide_hover_tooltip(3, col_alpha)
            .expect("expected hover for Symbol `sym.alpha`");
        assert!(
            alpha_hover.markdown.contains("U+03B1"),
            "expected U+03B1 for sym.alpha, got:\n{}",
            alpha_hover.markdown
        );

        let col_alt = "$pi + pi.alt$".find("alt").unwrap() as u32 + 1;
        let pi_alt_hover = session
            .ide_hover_tooltip(4, col_alt)
            .expect("expected hover for math symbol `pi.alt`");
        assert!(
            pi_alt_hover.markdown.contains("U+03D6"),
            "expected U+03D6 for pi.alt, got:\n{}",
            pi_alt_hover.markdown
        );

        // Nested element function (`table.cell`).
        let col_cell = "#table(columns: 2, table.cell[A], [B])"
            .find("cell")
            .unwrap() as u32
            + 1;
        let cell_hover = session
            .ide_hover_tooltip(5, col_cell)
            .expect("expected hover for `table.cell`");
        assert!(
            cell_hover.markdown.contains("#cell("),
            "expected #cell signature, got:\n{}",
            cell_hover.markdown
        );
        assert!(cell_hover.markdown.contains("## colspan (named)"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_page_band_crops_to_exact_physical_pixels_and_bounds_session_rgba_ram() {
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_inproc_band_and_lru_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let entry = dir.join("multi.typ");

        let mut source = String::from("#set page(paper: \"a4\", margin: 1.5cm)\n");
        for i in 1..=6 {
            source.push_str(&format!(
                "= Chapter {i}: High-DPI Sharpness Verification\n\n\
                 Paragraph text on page {i} verifying exact 1:1 physical-pixel band rendering.\n"
            ));
            if i < 6 {
                source.push_str("#pagebreak()\n");
            }
        }
        fs::write(&entry, &source).expect("write multi.typ");

        let session = InProcessTypstSession::new();
        let out = session.compile_paged_with_options(&dir, &entry, &source, 1.5, false, 0, 2);
        assert!(
            out.succeeded,
            "expected clean compile: {:?}",
            out.diagnostics
        );
        assert_eq!(out.pages.len(), 6);

        // 1. Render a cropped viewport band `[0..220pt]` at 3.2 px/pt (230 PPI).
        let band = session
            .render_page_band(0, 0.0, 220.0, 3.2, false)
            .expect("expected cropped HiDPI band for page 0");
        assert_eq!(band.page_index, 0);
        assert!(band.y0_pt() <= 0.1);
        assert!((band.y1_pt() - 220.0).abs() <= 1.0);
        assert!(
            (band.rgba_buffer.width as f32 - 595.28 * 3.2).abs() <= 2.5,
            "expected exact 1:1 physical width (~1905 px), got {}",
            band.rgba_buffer.width
        );
        assert!(
            band.rgba_buffer.height >= 690 && band.rgba_buffer.height <= 720,
            "expected cropped band height (~704 px, << full 2694 px page), got {}",
            band.rgba_buffer.height
        );
        // Verify non-white text ink is actually rasterized inside the cropped band!
        let dark_pixels = band
            .rgba_buffer
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] < 120 && px[1] < 120 && px[2] < 120 && px[3] > 200)
            .count();
        assert!(
            dark_pixels > 500,
            "expected rendered typography ink inside cropped band, found only {dark_pixels} dark pixels"
        );
        assert!(band.covers(10.0, 200.0, 320));
        assert!(!band.covers(10.0, 320.0, 320));
        assert!(!band.covers(10.0, 200.0, 400));

        // 2. Rasterize all 6 pages sequentially at 2.2 px/pt (~10 MiB/page = ~60 MiB unbounded)
        //    and assert the session's resident RGBA cache stays strictly <= MAX_CACHED_RGBA_BYTES!
        for idx in 0..6 {
            let rendered = session.render_pages_at_scale(&[idx], 2.2, false);
            assert_eq!(rendered.len(), 1);
            assert!(rendered[0].is_rgba());
            assert!(
                session.cached_rgba_bytes() <= MAX_CACHED_RGBA_BYTES,
                "resident session RGBA cache ({} bytes) exceeded MAX_CACHED_RGBA_BYTES ({} bytes) after page {idx}",
                session.cached_rgba_bytes(),
                MAX_CACHED_RGBA_BYTES
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
