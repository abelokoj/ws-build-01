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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use typst::diag::{FileError, FileResult, Severity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::introspection::PagedPosition;
use typst::layout::{Abs, Frame, FrameItem, Point, Size, Transform};
use typst::model::Destination;
use typst::syntax::package::PackageSpec as TypstPackageSpec;
use typst::syntax::{DiagSpan, FileId, RootedPath, Side, Source, VirtualPath, VirtualRoot};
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
    BackendError, CompileOutput, CompiledPageMeta, DiagnosticSeverity, RenderedTypstPage,
    TypstCompilerBackend, TypstDiagnostic,
};
use crate::config::TinymistConfig;
use crate::dark_mode::invert_png_preserving_images;
use crate::export::{ExportFormat, PdfStandard};
use crate::lsp_client::{LspCompletionItem, LspHoverInfo, LspLocation, TinymistLspClient};
use crate::pdf_text::{PageTextLayer, TextRun};
use crate::preview_sync::{PageRect, PreviewSpatialIndex, SourceSpan};
use crate::synctex::{EditorJumpTarget, PreviewJumpTarget};

/// Monotonic counter isolating per-session disk directories for direct-file PNG rendering.
static INPROC_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

/// Default preview rasterization scale (`144 PPI = 2.0 px/pt`, sharp at 100%–130% zoom).
pub const DEFAULT_PREVIEW_PIXEL_PER_PT: f32 = 2.0;

/// Minimum allowed zoom-exact rasterization scale (`72 PPI = 1.0 px/pt`).
pub const MIN_RENDER_PIXEL_PER_PT: f32 = 1.0;

/// Maximum allowed zoom-exact rasterization scale (`432 PPI = 6.0 px/pt`, razor sharp at 300%+).
pub const MAX_RENDER_PIXEL_PER_PT: f32 = 6.0;

/// Process-wide lazily initialized Typst font store (embedded + system fonts loaded once).
fn shared_font_store() -> &'static Arc<FontStore> {
    static STORE: OnceLock<Arc<FontStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut store = FontStore::new();
        store.extend(kit_fonts::embedded());
        store.extend(kit_fonts::system());
        Arc::new(store)
    })
}

/// Process-wide lazily initialized Typst standard library with HTML + A11y features enabled.
fn shared_library() -> &'static Arc<LazyHash<Library>> {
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

/// Cached compiled snapshot held inside [`InProcessTypstSession`] for instant zoom-exact
/// rasterization, link lookup, and offline `typst-ide` queries.
struct CachedSessionState {
    world: Option<EcclesiaTypstWorld>,
    document: Option<Arc<PagedDocument>>,
    render_rev: u64,
    last_scale_bucket: u32,
}

/// Per-document stateful in-process Typst engine session.
///
/// Compiles `.typ` sources with zero subprocesses, retains the compiled `Arc<PagedDocument>` in RAM
/// for zoom-exact on-demand rasterization (`300%+` crisp rendering without recompiling), and serves
/// sub-millisecond `typst-ide` hover tooltips, SyncTeX jumps, completions, and live HTML previews.
pub struct InProcessTypstSession {
    render_root: PathBuf,
    state: Mutex<CachedSessionState>,
}

impl InProcessTypstSession {
    /// Creates a new isolated in-process Typst session with its own revision-scoped render directory.
    #[must_use]
    pub fn new() -> Self {
        let seq = INPROC_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let render_root = std::env::temp_dir().join(format!(
            "ecclesia_typst_inproc_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::create_dir_all(&render_root);
        Self {
            render_root,
            state: Mutex::new(CachedSessionState {
                world: None,
                document: None,
                render_rev: 0,
                last_scale_bucket: 200,
            }),
        }
    }

    /// Compiles `live_source` for `entry_file` inside `workspace_root` completely in-process,
    /// rasterizes initial preview pages at `pixel_per_pt` (clamped to `1.0..=6.0`), and extracts
    /// clickable links + native page text layers in one pass.
    #[must_use]
    pub fn compile_paged(
        &self,
        workspace_root: &Path,
        entry_file: &Path,
        live_source: &str,
        pixel_per_pt: f32,
        dark_mode: bool,
    ) -> InProcessCompileOutput {
        let started = Instant::now();
        let scale = sanitize_pixel_per_pt(pixel_per_pt);
        let world = EcclesiaTypstWorld::new(workspace_root, entry_file, live_source);
        let warned = typst::compile::<PagedDocument>(&world);

        let mut diagnostics: Vec<TypstDiagnostic> = warned
            .warnings
            .iter()
            .map(|d| source_diagnostic_to_ecclesia(&world, d))
            .collect();

        match warned.output {
            Ok(doc) => {
                let doc = Arc::new(doc);
                let rev = {
                    let mut guard = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.render_rev = guard.render_rev.saturating_add(1);
                    guard.last_scale_bucket = (scale * 100.0).round() as u32;
                    let r = guard.render_rev;
                    guard.document = Some(Arc::clone(&doc));
                    guard.world = Some(world);
                    r
                };

                let rev_dir = self.render_root.join(format!("rev-{rev}"));
                let _ = fs::create_dir_all(&rev_dir);

                let ppi = (scale * 72.0).round().max(72.0) as u32;
                let opts = RenderOptions {
                    pixel_per_pt: Scalar::new(f64::from(scale)),
                    render_bleed: false,
                };

                let mut pages = Vec::with_capacity(doc.pages().len());
                let mut links = Vec::new();
                let mut text_layers = Vec::with_capacity(doc.pages().len());

                for (page_index, page) in doc.pages().iter().enumerate() {
                    let w_pt = (page.frame.width().to_pt() as f32).max(1.0);
                    let h_pt = (page.frame.height().to_pt() as f32).max(1.0);

                    // Extract clickable links & native text runs directly from the layout frame.
                    let mut page_runs = Vec::new();
                    extract_frame_links_and_text(
                        &doc,
                        page_index,
                        &page.frame,
                        Transform::identity(),
                        &mut links,
                        &mut page_runs,
                    );
                    text_layers.push(PageTextLayer {
                        page_index,
                        width_pt: w_pt,
                        height_pt: h_pt,
                        runs: page_runs,
                    });

                    // Rasterize page directly via `typst-render` (`tiny-skia`) and save PNG.
                    let pixmap = typst_render::render(page, &opts);
                    let png_path = rev_dir.join(format!("page-{page_index}.png"));
                    if let Ok(mut png_bytes) = pixmap.encode_png() {
                        if dark_mode && let Some(inv) = invert_png_preserving_images(&png_bytes) {
                            png_bytes = inv;
                        }
                        if fs::write(&png_path, &png_bytes).is_ok() {
                            pages.push(RenderedTypstPage::from_png_file(
                                page_index,
                                png_path,
                                png_bytes.len(),
                                pixmap.width(),
                                pixmap.height(),
                                ppi,
                                rev,
                            ));
                        }
                    }
                }

                // Prune older revision directories (> 2 revisions behind) to keep temp disk clean.
                prune_old_revisions(&self.render_root, rev);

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

    /// Re-rasterizes a single cached page directly from `Arc<PagedDocument>` at an exact zoom scale
    /// (`pixel_per_pt` in `1.0..=6.0`) without recompiling the Typst document.
    ///
    /// Returns an updated [`RenderedTypstPage`] pointing to `rev-{N}/page-{p}-z{scale_x100}.png`.
    #[must_use]
    pub fn render_page_at_scale(
        &self,
        page_index: usize,
        pixel_per_pt: f32,
        dark_mode: bool,
    ) -> Option<RenderedTypstPage> {
        let scale = sanitize_pixel_per_pt(pixel_per_pt);
        let scale_bucket = (scale * 100.0).round() as u32;
        let (doc, rev) = {
            let guard = self.state.lock().ok()?;
            (guard.document.as_ref().map(Arc::clone)?, guard.render_rev)
        };
        let page = doc.pages().get(page_index)?;
        let rev_dir = self.render_root.join(format!("rev-{rev}"));
        let _ = fs::create_dir_all(&rev_dir);

        let mode_tag = if dark_mode { "d" } else { "l" };
        let png_path = rev_dir.join(format!("page-{page_index}-z{scale_bucket}-{mode_tag}.png"));
        let ppi = (scale * 72.0).round().max(72.0) as u32;

        // Reuse cached zoom-exact PNG if already rendered for this exact revision & scale.
        if let Ok(meta) = fs::metadata(&png_path)
            && meta.len() > 0
            && let Some((w_px, h_px)) = read_cached_png_dims(&png_path)
        {
            return Some(RenderedTypstPage::from_png_file(
                page_index,
                png_path,
                meta.len() as usize,
                w_px,
                h_px,
                ppi,
                rev,
            ));
        }

        let opts = RenderOptions {
            pixel_per_pt: Scalar::new(f64::from(scale)),
            render_bleed: false,
        };
        let pixmap = typst_render::render(page, &opts);
        let mut png_bytes = pixmap.encode_png().ok()?;
        if dark_mode && let Some(inv) = invert_png_preserving_images(&png_bytes) {
            png_bytes = inv;
        }
        fs::write(&png_path, &png_bytes).ok()?;

        Some(RenderedTypstPage::from_png_file(
            page_index,
            png_path,
            png_bytes.len(),
            pixmap.width(),
            pixmap.height(),
            ppi,
            rev,
        ))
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
        let warned = typst::compile::<HtmlDocument>(&world);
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

    /// Computes a live `typst-ide` hover tooltip at 0-based `(line, utf16_col)` — including
    /// live evaluated expression values (`#let x = 2 + 2; #x` -> `4`), lengths, labels, and docs!
    #[must_use]
    pub fn ide_hover_tooltip(&self, line: u32, utf16_col: u32) -> Option<LspHoverInfo> {
        let guard = self.state.lock().ok()?;
        let world = guard.world.as_ref()?;
        let source = world.main_source();
        let byte_offset = utf16_line_col_to_byte(&source, line, utf16_col);
        let doc = guard.document.as_deref();

        let tip = typst_ide::tooltip(world, doc, &source, byte_offset, Side::After)
            .or_else(|| typst_ide::tooltip(world, doc, &source, byte_offset, Side::Before))?;

        let (contents, markdown) = match tip {
            Tooltip::Text(t) => {
                let s = t.to_string();
                (s.clone(), s)
            }
            Tooltip::Code(code) => {
                let c = code.to_string();
                let md = format!("```typst\n{c}\n```");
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

impl Drop for InProcessTypstSession {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.render_root);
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
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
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

fn read_cached_png_dims(path: &Path) -> Option<(u32, u32)> {
    let header = fs::read(path).ok()?;
    crate::dark_mode::read_png_dimensions(&header)
}

fn prune_old_revisions(render_root: &Path, current_rev: u64) {
    let keep_min = current_rev.saturating_sub(1);
    let Ok(entries) = fs::read_dir(render_root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if let Some(num_str) = name_str.strip_prefix("rev-")
            && let Ok(rev) = num_str.parse::<u64>()
            && rev < keep_min
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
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
        assert!(out.pages[0].is_file_png());
        assert!(out.pages[0].svg_path.as_ref().is_some_and(|p| p.is_file()));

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
}
