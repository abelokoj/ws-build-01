//! VS Code Tinymist + `typst.app` Sidebar Studio UI for Ecclesia Editor.
//!
//! Implements all seven Studio tabs inside the Typst Studio drawer:
//! - [`TypstStudioTab::Symbols`]: Clickable official Typst 0.15.1 `sym.*` Symbol Icon Grid across
//!   all 26 Tinymist categories with live search, category pills, recent-symbol history, and an
//!   offline collapsible **Draw Symbol (Detypify)** 160×160 handwriting recognition pad.
//! - [`TypstStudioTab::Outline`]: Live document metrics, active-heading-highlighted clickable
//!   headings outline, `<label>` / `@ref` inspector, Bibliography Citations (`@bibkey`), and
//!   clickable compiler diagnostics.
//! - [`TypstStudioTab::Docs`]: Searchable Typst command reference with signatures, summaries,
//!   examples, and one-click snippet insertion.
//! - [`TypstStudioTab::Templates`]: Discovered workspace / Tinymist `@preview` & `@local` package
//!   explorer plus curated starter template gallery with one-click `#import` insertion and starter
//!   replacement.
//! - [`TypstStudioTab::Fonts`]: Live Project Fonts (`.ttf`/`.otf`/`.ttc` in workspace) and System
//!   Fonts explorer rendering each font name & `"Ag  AaBbCc 0123"` specimen in its own live
//!   typeface before inserting `#set text(font: "...")`.
//! - [`TypstStudioTab::Export`]: Full Tinymist export hub (`PDF 1.7`, `PDF/A-2b`, `PDF/A-3b`,
//!   `PDF/UA-1`, `PNG`, `SVG`, `HTML`, `Bundle`, `Markdown`, `LaTeX`, `DOCX`, `Plain Text`,
//!   `PDFPC`), Custom Export Options modal trigger, Speedscope profiler, formatting, main-file
//!   pinning, cache controls, and live toolchain status.
//! - [`TypstStudioTab::Review`]: Local inline Review Comments threads (jump-to-line, replies,
//!   resolve/reopen, delete) and Document Snapshot History with `+N / -M` diff summary and
//!   one-click restore.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use ecclesia_typst::{
    BibEntry, DocumentSnapshot, ExportFormat, ExportOptions, OutlineHeading, PdfStandard,
    ReviewComment, SYMBOL_CATEGORIES, SnapshotHistoryStore, TypstDocEntry, TypstSymbol,
    TypstTemplateSpec, classify_handwritten_strokes, compact_symbol_tile_label,
    complete_typst_prefix, compute_typst_document_metrics, extract_typst_labels,
    extract_typst_outline, format_symbol_tooltip, is_typst_symbol_svg_cache_warm, search_symbols,
    symbols_by_category, typst_command_catalog, typst_symbol_catalog, typst_symbol_svg_data_uri,
    typst_template_gallery, warm_typst_symbol_svg_cache,
};
use ecclesia_ui::controls::{ButtonVariant, action_button, bar_tooltip, pill_badge, search_input};
use ecclesia_ui::icons::{Icon, icon_view, icon_view_sized, icon_view_tinted};
use ecclesia_ui::theme::DEFAULT_CODE_FONT_STACK;
use nsh_base::{button, theme};
use nsh_core::element::{BorderCurve, TouchClaim, cleanup};
use nsh_core::prelude::*;

use crate::settings::{
    TYPST_SYMBOL_BOX_SIZE_DEFAULT, TYPST_SYMBOL_BOX_SIZE_MAX, TYPST_SYMBOL_BOX_SIZE_MIN,
    TYPST_SYMBOL_BOX_SIZE_STEP, TYPST_SYMBOL_FILL_PCT_MAX, TYPST_SYMBOL_FILL_PCT_MIN,
    step_typst_symbol_box_size,
};
use crate::typst_preview::TypstLiveState;

/// Transparent 1x1 SVG placeholder URI used while the compiled Typst SVG cache warms so every
/// symbol tile mounts a single lightweight `<image>` node with zero per-tile `when()` overhead.
const EMPTY_TILE_SVG_URI: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxIiBoZWlnaHQ9IjEiLz4=";

/// Upper bound for symbol search results so every symbol in the full Typst 0.15.1 catalog renders.
const MAX_SYMBOL_TILES: usize = 2048;

/// Initial number of Tinymist category sections mounted on Frame 0 under `"All"` so opening
/// Typst Studio commits instantaneously before the remaining sections stream in over 4 frames.
const INITIAL_MOUNTED_SYMBOL_SECTIONS: usize = 6;

/// Number of additional Tinymist category sections appended per animation frame under `"All"`.
const SYMBOL_SECTIONS_PER_FRAME: usize = 5;

/// Maximum number of recently used symbols retained in the `Recent` category.
const MAX_RECENT_SYMBOLS: usize = 16;

/// Maximum number of command documentation cards rendered per filter view.
const MAX_DOC_CARDS: usize = 16;

/// Maximum number of system font rows rendered per filter view.
const MAX_FONT_ROWS: usize = 60;

/// Maximum number of discovered packages rendered per filter view.
const MAX_PACKAGE_ROWS: usize = 60;

/// Logical width and height of the offline Detypify handwriting pad in points.
const DETYPIFY_PAD_PX: f32 = 160.0;

/// Maximum total ink dots rendered on the Detypify pad to keep drag responsiveness at 60+ fps.
const MAX_DETYPIFY_INK_DOTS: usize = 360;

/// Active sub-tab displayed inside the Tinymist Typst Studio sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypstStudioTab {
    /// Clickable full Typst 0.15.1 Symbol Icon Grid across all 26 Tinymist categories + offline Detypify pad.
    #[default]
    Symbols,
    /// Document outline, active heading highlight, metrics, `<label>`/`@ref`, `@bibkey`, and diagnostics.
    Outline,
    /// Typst command documentation and snippet reference explorer.
    Docs,
    /// Curated starter templates and discovered `@preview` / `@local` packages.
    Templates,
    /// Live Project & System Typst font explorer (`"Ag"`) with live typeface specimens.
    Fonts,
    /// Export presets, custom export options, profiler, formatting, pinning, cache, and toolchain status.
    Export,
    /// Local inline Review Comments and Document Snapshot History.
    Review,
}

impl TypstStudioTab {
    /// Ordered list of all seven studio tabs for the top icon tab strip.
    pub const ALL: [Self; 7] = [
        Self::Symbols,
        Self::Outline,
        Self::Docs,
        Self::Templates,
        Self::Fonts,
        Self::Export,
        Self::Review,
    ];

    /// Short human-readable label for this tab.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Symbols => "Symbols",
            Self::Outline => "Outline",
            Self::Docs => "Docs",
            Self::Templates => "Templates",
            Self::Fonts => "Fonts",
            Self::Export => "Export",
            Self::Review => "Review",
        }
    }

    /// Monochrome Lucide icon for this tab.
    #[must_use]
    pub const fn icon(self) -> Icon {
        match self {
            Self::Symbols => Icon::Sigma,
            Self::Outline => Icon::ListTree,
            Self::Docs => Icon::Code,
            Self::Templates => Icon::Sparkles,
            Self::Fonts => Icon::Type,
            Self::Export => Icon::Download,
            Self::Review => Icon::FileText,
        }
    }
}

/// Export targets exposed in the Tinymist Export Hub and Interactive Export Modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypstExportAction {
    /// Standard PDF 1.7 document.
    Pdf17,
    /// Archival PDF/A-2b document.
    PdfA2b,
    /// Archival PDF/A-3b document.
    PdfA3b,
    /// Accessible tagged PDF/UA-1 document.
    PdfUa1,
    /// Rasterized PNG page output.
    Png,
    /// Scalable SVG vector page output.
    Svg,
    /// Experimental HTML output.
    Html,
    /// Multi-artifact Typst / Tinymist bundle output.
    Bundle,
    /// Markdown export via Tinymist.
    Markdown,
    /// LaTeX (`.tex`) export via Tinymist.
    Tex,
    /// Microsoft Word (`.docx`) export via Tinymist.
    Docx,
    /// Plain text extraction via Tinymist.
    Text,
    /// Presenter-console `.pdfpc` notes metadata via Tinymist.
    Pdfpc,
}

impl TypstExportAction {
    /// Ordered list of all 13 export actions rendered in the Export Hub and Export Modal.
    pub const ALL: [Self; 13] = [
        Self::Pdf17,
        Self::PdfA2b,
        Self::PdfA3b,
        Self::PdfUa1,
        Self::Png,
        Self::Svg,
        Self::Html,
        Self::Bundle,
        Self::Markdown,
        Self::Tex,
        Self::Docx,
        Self::Text,
        Self::Pdfpc,
    ];

    /// Compact button label for this export format.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pdf17 => "PDF 1.7",
            Self::PdfA2b => "PDF/A-2b",
            Self::PdfA3b => "PDF/A-3b",
            Self::PdfUa1 => "PDF/UA-1",
            Self::Png => "PNG",
            Self::Svg => "SVG",
            Self::Html => "HTML",
            Self::Bundle => "Bundle",
            Self::Markdown => "Markdown",
            Self::Tex => "LaTeX",
            Self::Docx => "DOCX",
            Self::Text => "Plain Text",
            Self::Pdfpc => "PDFPC",
        }
    }

    /// Returns `true` when this target produces a PDF document.
    #[must_use]
    pub const fn is_pdf(self) -> bool {
        matches!(
            self,
            Self::Pdf17 | Self::PdfA2b | Self::PdfA3b | Self::PdfUa1
        )
    }

    /// Returns `true` when this target produces per-page or merged PNG/SVG image output.
    #[must_use]
    pub const fn is_image_export(self) -> bool {
        matches!(self, Self::Png | Self::Svg)
    }

    /// Default filename suffix (including extension, e.g. `".pdf"`, `"-a2b.pdf"`, `"-{p}.png"`).
    #[must_use]
    pub const fn output_filename_suffix(self, merged: bool) -> &'static str {
        match self {
            Self::Pdf17 => ".pdf",
            Self::PdfA2b => "-a2b.pdf",
            Self::PdfA3b => "-a3b.pdf",
            Self::PdfUa1 => "-ua1.pdf",
            Self::Png if merged => ".png",
            Self::Png => "-{p}.png",
            Self::Svg if merged => ".svg",
            Self::Svg => "-{p}.svg",
            Self::Html => ".html",
            Self::Bundle => ".bundle",
            Self::Markdown => ".md",
            Self::Tex => ".tex",
            Self::Docx => ".docx",
            Self::Text => ".txt",
            Self::Pdfpc => ".pdfpc",
        }
    }

    /// Converts this UI export action plus [`ExportOptions`] into an `ecclesia_typst::ExportFormat`.
    #[must_use]
    pub fn to_export_format(self, default_ppi: u32, options: &ExportOptions) -> ExportFormat {
        match self {
            Self::Pdf17 => ExportFormat::Pdf(PdfStandard::Pdf17),
            Self::PdfA2b => ExportFormat::Pdf(PdfStandard::PdfA2b),
            Self::PdfA3b => ExportFormat::Pdf(PdfStandard::PdfA3b),
            Self::PdfUa1 => ExportFormat::Pdf(PdfStandard::PdfUa1),
            Self::Png => ExportFormat::Png {
                ppi: options.ppi.unwrap_or(default_ppi).clamp(72, 2400),
                merged: options.merged,
            },
            Self::Svg => ExportFormat::Svg {
                merged: options.merged,
            },
            Self::Html => ExportFormat::Html,
            Self::Bundle => ExportFormat::Bundle,
            Self::Markdown => ExportFormat::Markdown,
            Self::Tex => ExportFormat::Tex,
            Self::Docx => ExportFormat::Docx,
            Self::Text => ExportFormat::PlainText,
            Self::Pdfpc => ExportFormat::Pdfpc,
        }
    }
}

/// High-level actions emitted by the upgraded Typst Studio sidebar tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypstStudioAction {
    /// Open the Interactive Export Options modal (`typst_modals::export_modal_view`).
    OpenExportModal,
    /// Profile the active Typst document and save a Speedscope flamegraph JSON.
    ProfileDocument,
    /// Open the Review Comment composer anchored to the active editor selection.
    AddCommentOnSelection,
    /// Open the Review Comment composer to reply to an existing comment thread by ID.
    ReplyToComment(String),
    /// Toggle a review comment thread's resolved flag (`true` = resolved, `false` = reopened).
    ToggleResolveComment {
        /// Stable [`ReviewComment::id`].
        id: String,
        /// Target resolved state.
        resolved: bool,
    },
    /// Permanently delete a review comment thread by ID.
    DeleteComment(String),
    /// Capture a new manual snapshot of the active document buffer.
    SaveSnapshot,
    /// Restore a saved snapshot into the active editor buffer by [`DocumentSnapshot::id`].
    RestoreSnapshot(u64),
}

/// Shared reactive state handles passed into [`typst_studio_view`].
#[derive(Clone, Copy)]
pub(crate) struct TypstStudioContext {
    pub buffer_text: Signal<String>,
    pub sym_query: Signal<String>,
    pub sym_category: Signal<SharedString>,
    pub recent_symbols: Signal<Vec<String>>,
    pub studio_tab: Signal<TypstStudioTab>,
    pub docs_query: Signal<String>,
    pub fonts_query: Signal<String>,
    pub available_fonts: Signal<Vec<String>>,
    /// Project-local font family names discovered from workspace `.ttf`/`.otf`/`.ttc` files.
    pub project_fonts: Signal<Vec<String>>,
    pub pinned_main: Signal<Option<String>>,
    pub preview_dark: Signal<bool>,
    pub slide_mode: Signal<bool>,
    pub icon_size_px: Signal<u16>,
    /// Independent box size (in px, `42..=128`, default `64`) for the Math & Typst Symbol tiles
    /// so zooming symbol boxes never alters the top toolbar or activity rail heights.
    pub symbol_box_size_px: Signal<u16>,
    /// Show compact Typst command names beneath each symbol tile (`true` = Option A, `false` = Option B).
    pub symbol_show_names: Signal<bool>,
    /// Percentage (`50..=100`, default `92`) of each symbol box stage filled by the Typst SVG glyph.
    pub symbol_fill_pct: Signal<u16>,
    /// `true` while the pointer is hovering over the left Typst Studio Symbols drawer.
    pub symbols_hovered: Signal<bool>,
    /// `true` while keyboard focus resides inside the left Typst Studio Symbols pane.
    pub symbols_focused: Signal<bool>,
    pub live_state: Signal<TypstLiveState>,
    /// Active 1-based editor caret line used to highlight the enclosing heading in Outline.
    pub current_cursor_line: Signal<u32>,
    /// Parsed `.bib` / Hayagriva `.yml` bibliography citations for one-click `@key` insertion.
    pub bib_entries: Signal<Vec<BibEntry>>,
    /// Discovered workspace / Tinymist packages as `(namespace, name, versions)`.
    pub packages: Signal<Vec<(String, String, Vec<String>)>>,
    /// Active file's inline review comments (`ecclesia_typst::ReviewComment`).
    pub review_comments: Signal<Vec<ReviewComment>>,
    /// Active file's local document snapshots (`ecclesia_typst::DocumentSnapshot`, newest first).
    pub snapshots: Signal<Vec<DocumentSnapshot>>,
}

/// Compact owned view model for one rendered symbol tile.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SymbolTileItem {
    typst_name: String,
    short_name: String,
    description: String,
    tooltip: String,
}

impl SymbolTileItem {
    fn from_symbol(s: &TypstSymbol) -> Self {
        Self {
            typst_name: s.typst_name.to_owned(),
            short_name: compact_symbol_tile_label(s.typst_name),
            description: s.description.to_owned(),
            tooltip: format_symbol_tooltip(s.typst_name, s.description, s.unicode),
        }
    }
}

/// Computed tile box and SVG glyph stage dimensions for one Math & Typst symbol tile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SymbolTileGeometry {
    pub tile_w: f32,
    pub tile_h: f32,
    pub svg_w: f32,
    pub svg_h: f32,
    pub label_font_px: f32,
    pub label_line_h: f32,
}

/// Computes responsive symbol box and Typst SVG dimensions from the user's box size (`42..=128` px),
/// `show_names` (Option A with compact label vs Option B glyph-only square), and `fill_pct`
/// (`50..=100`, default `92`).
#[must_use]
pub(crate) fn compute_symbol_tile_geometry(
    box_size_px: u16,
    show_names: bool,
    fill_pct: u16,
) -> SymbolTileGeometry {
    let box_px = f32::from(box_size_px.clamp(TYPST_SYMBOL_BOX_SIZE_MIN, TYPST_SYMBOL_BOX_SIZE_MAX));
    let fill =
        f32::from(fill_pct.clamp(TYPST_SYMBOL_FILL_PCT_MIN, TYPST_SYMBOL_FILL_PCT_MAX)) / 100.0;
    // Account for 1px border on all sides (2px) plus tight 1px inner padding (2px) = 4px total.
    let chrome_px = 4.0_f32;

    if show_names {
        let label_font_px = (box_px * 0.148).clamp(8.5, 13.0);
        let label_line_h = (label_font_px + 2.0).ceil();
        let tile_w = box_px;
        // Slight vertical headroom keeps the glyph stage near-square without changing column count.
        let tile_h = box_px + (label_line_h * 0.45).round();
        let stage_w = (tile_w - chrome_px).max(16.0);
        let stage_h = (tile_h - chrome_px - label_line_h - 1.0).max(16.0);
        let svg_w = (stage_w * fill).max(14.0);
        let svg_h = (stage_h * fill).max(14.0);
        SymbolTileGeometry {
            tile_w,
            tile_h,
            svg_w,
            svg_h,
            label_font_px,
            label_line_h,
        }
    } else {
        let tile_w = box_px;
        let tile_h = box_px;
        let stage = (box_px - chrome_px).max(16.0);
        let svg_dim = (stage * fill).max(14.0);
        SymbolTileGeometry {
            tile_w,
            tile_h,
            svg_w: svg_dim,
            svg_h: svg_dim,
            label_font_px: 0.0,
            label_line_h: 0.0,
        }
    }
}

/// Stable `test_id` slug for a categorized symbol section heading (e.g. `"Set Theory"` ->
/// `"symbol-section-set-theory"`, `"Function & Category"` -> `"symbol-section-function-category"`).
#[must_use]
fn symbol_category_section_test_id(category: &str) -> String {
    let mut slug = String::with_capacity(category.len());
    for ch in category.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    format!("symbol-section-{trimmed}")
}

/// Dynamic search placeholder reflecting the live official Typst 0.15.1 symbol catalog count.
fn symbol_search_placeholder() -> &'static str {
    static PLACEHOLDER: OnceLock<&'static str> = OnceLock::new();
    PLACEHOLDER.get_or_init(|| {
        let total = typst_symbol_catalog().len();
        Box::leak(format!("Search all {total} Typst & math symbols...").into_boxed_str())
    })
}

/// Compact owned view model for one Detypify handwritten symbol recognition match.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DetypifyMatchItem {
    unicode: String,
    typst_name: String,
    description: String,
    confidence_pct: u8,
}

/// Compact owned view model for one command documentation card.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DocCardItem {
    name: String,
    kind: String,
    signature: String,
    summary: String,
    example: String,
    insert_text: String,
}

impl DocCardItem {
    fn from_entry(entry: &TypstDocEntry) -> Self {
        Self {
            name: entry.name.to_owned(),
            kind: entry.kind.to_owned(),
            signature: entry.signature.to_owned(),
            summary: entry.summary.to_owned(),
            example: entry.example.to_owned(),
            insert_text: entry.insert_text.to_owned(),
        }
    }
}

/// Compact owned view model for one template card in the gallery.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TemplateCardItem {
    id: String,
    name: String,
    category: String,
    package_spec: String,
    description: String,
    import_snippet: String,
    starter_document: String,
}

impl TemplateCardItem {
    fn from_spec(spec: &TypstTemplateSpec) -> Self {
        Self {
            id: spec.id.to_owned(),
            name: spec.name.to_owned(),
            category: spec.category.to_owned(),
            package_spec: spec.package_spec.to_owned(),
            description: spec.description.to_owned(),
            import_snippet: spec.import_snippet.to_owned(),
            starter_document: spec.starter_document.to_owned(),
        }
    }
}

/// Compact owned view model for one discovered `@preview` / `@local` package row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PackageRowItem {
    key: String,
    namespace: String,
    name: String,
    latest_version: String,
    version_count: usize,
    spec_display: String,
    import_snippet: String,
}

/// Renders the complete VS Code Tinymist + `typst.app` Sidebar Studio inside the Typst Studio drawer.
///
/// `on_jump_to_line` receives 1-based `(line, col)` coordinates so clicking headings, `@ref`
/// usages, diagnostics, or review comments moves the editor caret directly to the target span.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typst_studio_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_replace_buffer: impl Fn(String, &'static str) + Copy + 'static,
    on_export: impl Fn(TypstExportAction) + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_toggle_pin_main: impl Fn() + Copy + 'static,
    on_refresh_fonts: impl Fn() + Copy + 'static,
    on_clear_cache: impl Fn() + Copy + 'static,
    on_compile_now: impl Fn() + Copy + 'static,
    on_open_preview: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
    on_set_symbol_box_size: impl Fn(u16) + Copy + 'static,
    on_toggle_symbol_show_names: impl Fn() + Copy + 'static,
    on_jump_to_line: impl Fn(u32, u32) + Copy + 'static,
    on_studio_action: impl Fn(TypstStudioAction) + Copy + 'static,
) -> impl IntoElement {
    let svg_cache_ready = signal(is_typst_symbol_svg_cache_warm());
    if !svg_cache_ready.get_untracked() {
        spawn(async move {
            let _ = blocking(warm_typst_symbol_svg_cache).await;
            svg_cache_ready.set(true);
        });
    }

    view()
        .flex_col()
        .gap_2()
        .w_full()
        .child(studio_tab_strip(
            cx,
            on_decrease_icon_size,
            on_reset_icon_size,
            on_increase_icon_size,
        ))
        .child(quick_action_bar(
            cx,
            on_open_preview,
            on_format_doc,
            on_toggle_pin_main,
            on_open_settings,
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Symbols,
            move || {
                symbols_tab_view(
                    cx,
                    svg_cache_ready,
                    on_insert_snippet,
                    on_set_symbol_box_size,
                    on_toggle_symbol_show_names,
                )
            },
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Outline,
            move || outline_tab_view(cx, on_insert_snippet, on_jump_to_line, on_open_preview),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Docs,
            move || docs_tab_view(cx, on_insert_snippet),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Templates,
            move || templates_tab_view(cx, on_insert_snippet, on_replace_buffer),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Fonts,
            move || fonts_tab_view(cx, on_insert_snippet, on_refresh_fonts),
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Export,
            move || {
                export_tab_view(
                    cx,
                    on_export,
                    on_format_doc,
                    on_toggle_pin_main,
                    on_clear_cache,
                    on_compile_now,
                    on_open_settings,
                    on_studio_action,
                )
            },
        ))
        .child(when(
            move || cx.studio_tab.get() == TypstStudioTab::Review,
            move || review_tab_view(cx, on_jump_to_line, on_studio_action),
        ))
}

/// Top 7-tab accessible icon strip highlighting the active tab with `theme().accent`,
/// accompanied by inline `-` / `size` / `+` Typst icon size controls.
fn studio_tab_strip(
    cx: TypstStudioContext,
    on_decrease_icon_size: impl Fn() + Copy + 'static,
    on_reset_icon_size: impl Fn() + Copy + 'static,
    on_increase_icon_size: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let tab_icon_px = move || f32::from(cx.icon_size_px.get()).clamp(16.0, 26.0);
    let mut strip = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(2.0))
        .p_1()
        .rounded(move || theme().radius * 0.75)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border);

    for tab in TypstStudioTab::ALL {
        strip = strip.child(
            button()
                .on_press(move || cx.studio_tab.set(tab))
                .accessibility_label(tab.label())
                .tooltip(bar_tooltip(tab.label()))
                .selected(move || cx.studio_tab.get() == tab)
                .cursor(Cursor::Pointer)
                .flex_1()
                .h(move || px((tab_icon_px() + 12.0).clamp(24.0, 36.0)))
                .items_center()
                .justify_center()
                .rounded(move || theme().radius * 0.55)
                .border_curve(BorderCurve::Continuous)
                .hover(|s| s.bg(move || theme().accent))
                .selected_style(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(icon_view_sized(tab.icon(), tab_icon_px)),
        );
    }

    view()
        .flex_col()
        .gap_1()
        .child(strip)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(move || cx.studio_tab.get().label())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(view().flex_1())
                .child(pill_badge(move || {
                    cx.live_state.with(|s| {
                        if s.compiling {
                            "Compiling...".to_owned()
                        } else if !s.pages.is_empty() {
                            format!("{}p | {}ms", s.pages.len(), s.compile_time_ms)
                        } else if s.detected_typst.is_some() {
                            "Tinymist Ready".to_owned()
                        } else {
                            "Setup Paths".to_owned()
                        }
                    })
                })),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text("Icon size")
                        .text_xs()
                        .mr(px(2.0))
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    button()
                        .on_press(on_decrease_icon_size)
                        .accessibility_label("Decrease Typst Icon Size")
                        .tooltip(bar_tooltip("Decrease Typst Icon Size"))
                        .cursor(Cursor::Pointer)
                        .w(px(22.0))
                        .h(px(22.0))
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_tinted(Icon::Minus, 12.0, move || {
                            theme().foreground
                        })),
                )
                .child(
                    button()
                        .on_press(on_reset_icon_size)
                        .accessibility_label("Reset Typst Icon Size")
                        .tooltip(bar_tooltip("Reset Typst Icon Size to 20px"))
                        .cursor(Cursor::Pointer)
                        .h(px(22.0))
                        .px(px(6.0))
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().muted)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            text(move || format!("{}px", cx.icon_size_px.get()))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    button()
                        .on_press(on_increase_icon_size)
                        .accessibility_label("Increase Typst Icon Size")
                        .tooltip(bar_tooltip("Increase Typst Icon Size"))
                        .cursor(Cursor::Pointer)
                        .w(px(22.0))
                        .h(px(22.0))
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_tinted(Icon::Plus, 12.0, move || {
                            theme().foreground
                        })),
                ),
        )
}

/// Compact quick-action bar directly below the studio tab strip.
fn quick_action_bar(
    cx: TypstStudioContext,
    on_open_preview: impl Fn() + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_toggle_pin_main: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .pb_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(compact_icon_action(
            Icon::BookOpen,
            "Preview",
            "Open Live Typst Preview",
            || false,
            on_open_preview,
        ))
        .child(
            button()
                .on_press(move || cx.preview_dark.update(|v| *v = !*v))
                .accessibility_label("Toggle Dark or Light Typst Preview")
                .tooltip(bar_tooltip("Toggle Dark or Light Typst Preview"))
                .selected(move || cx.preview_dark.get())
                .cursor(Cursor::Pointer)
                .h(px(28.0))
                .px(px(7.0))
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .rounded(move || theme().radius * 0.6)
                .border_curve(BorderCurve::Continuous)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .selected_style(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(when(
                    move || cx.preview_dark.get(),
                    move || icon_view(Icon::Sun, 16.0),
                ))
                .child(when(
                    move || !cx.preview_dark.get(),
                    move || icon_view(Icon::Moon, 16.0),
                ))
                .child(
                    text(move || {
                        if cx.preview_dark.get() {
                            "Light"
                        } else {
                            "Dark"
                        }
                    })
                    .text_xs()
                    .text_color(move || theme().secondary_foreground),
                ),
        )
        .child(compact_icon_action(
            Icon::Wand,
            "Format",
            "Format Typst document via typstyle",
            || false,
            on_format_doc,
        ))
        .child(compact_icon_action(
            Icon::Pin,
            "Pin",
            "Pin or unpin main Typst file",
            move || cx.pinned_main.with(Option::is_some),
            on_toggle_pin_main,
        ))
        .child(compact_icon_action(
            Icon::Settings,
            "Paths",
            "Configure Typst and Tinymist paths",
            || false,
            on_open_settings,
        ))
}

/// Tab 1: VS Code Tinymist Math & Typst Symbol Icon Grid + Collapsible Offline Detypify Pad.
fn symbols_tab_view(
    cx: TypstStudioContext,
    svg_cache_ready: Signal<bool>,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_set_symbol_box_size: impl Fn(u16) + Copy + 'static,
    on_toggle_symbol_show_names: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let total_catalog = typst_symbol_catalog().len();

    let symbols_pane_ref = element_ref();
    symbols_pane_ref.on_focus_in(move || cx.symbols_focused.set(true));
    symbols_pane_ref.on_focus_out(move || cx.symbols_focused.set(false));
    cleanup(move || {
        cx.symbols_focused.set(false);
    });

    let detypify_open: Signal<bool> = signal(false);
    let strokes: Signal<Vec<Vec<(f32, f32)>>> = signal(Vec::new());
    let drag_anchor: Rc<Cell<(f32, f32)>> = Rc::new(Cell::new((0.0, 0.0)));

    let detypify_dots = computed(move || {
        strokes.with(|all| {
            let mut dots: Vec<(usize, f32, f32)> = Vec::new();
            let mut seq = 0usize;
            for stroke in all {
                for &(x, y) in stroke {
                    if dots.len() >= MAX_DETYPIFY_INK_DOTS {
                        break;
                    }
                    dots.push((seq, x, y));
                    seq += 1;
                }
            }
            dots
        })
    });

    let detypify_matches = computed(move || {
        strokes.with(|all| {
            if all.is_empty() {
                return Vec::<DetypifyMatchItem>::new();
            }
            classify_handwritten_strokes(all, 8)
                .into_iter()
                .map(|m| DetypifyMatchItem {
                    unicode: m.symbol.unicode.to_owned(),
                    typst_name: m.symbol.typst_name.to_owned(),
                    description: m.symbol.description.to_owned(),
                    confidence_pct: (m.confidence * 100.0).round().clamp(1.0, 99.0) as u8,
                })
                .collect()
        })
    });

    // Shared tile geometry memo computed once per panel instead of per tile so zooming or
    // toggling display modes updates all 1,180+ mounted tiles with minimal reactive overhead.
    let tile_geom = computed(move || {
        compute_symbol_tile_geometry(
            cx.symbol_box_size_px.get(),
            cx.symbol_show_names.get(),
            cx.symbol_fill_pct.get(),
        )
    });

    // True when viewing the full "All" catalog with no search query, which renders all 26
    // official Tinymist Symbol View category sections (`Control`, `Space`, `Delimiters`, ...).
    // Never depends on `symbol_box_size_px`, `symbol_show_names`, or `symbol_fill_pct` so zooming
    // or toggling display modes performs zero list rebuilds!
    let is_grouped_all = computed(move || {
        if !cx.sym_query.get().trim().is_empty() {
            return false;
        }
        let category = cx.sym_category.get();
        let cat_str = category.as_str();
        cat_str.is_empty() || cat_str.eq_ignore_ascii_case("All")
    });

    let filtered_tiles = computed(move || {
        let query = cx.sym_query.get();
        let trimmed = query.trim();
        if !trimmed.is_empty() {
            let matches = search_symbols(trimmed, MAX_SYMBOL_TILES);
            let total = matches.len();
            let items: Vec<SymbolTileItem> = matches
                .into_iter()
                .take(MAX_SYMBOL_TILES)
                .map(SymbolTileItem::from_symbol)
                .collect();
            return (items, total);
        }

        let category = cx.sym_category.get();
        let cat_str = category.as_str();

        if cat_str.is_empty() || cat_str.eq_ignore_ascii_case("All") {
            return (Vec::new(), total_catalog);
        }

        if cat_str.eq_ignore_ascii_case("Recent") {
            let recents = cx.recent_symbols.get();
            let catalog = typst_symbol_catalog();
            let mut items = Vec::new();
            for name in recents.iter().take(MAX_RECENT_SYMBOLS) {
                if let Some(found) = catalog.iter().find(|s| s.typst_name == name.as_str()) {
                    items.push(SymbolTileItem::from_symbol(found));
                }
            }
            let total = items.len();
            return (items, total);
        }

        let cat_matches = symbols_by_category(cat_str);
        let total = cat_matches.len();
        let items: Vec<SymbolTileItem> = cat_matches
            .into_iter()
            .take(MAX_SYMBOL_TILES)
            .map(SymbolTileItem::from_symbol)
            .collect();
        (items, total)
    });

    // Build ordered, deduplicated category pill list starting with All & Recent.
    let mut categories: Vec<&'static str> = vec!["All", "Recent"];
    for cat in SYMBOL_CATEGORIES {
        if !categories
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(cat))
        {
            categories.push(cat);
        }
    }

    let mut category_bar = view().flex_row().flex_wrap().gap_1();
    for cat in categories {
        let is_cat_active = move || {
            let active = cx.sym_category.get();
            if active.is_empty() {
                cat == "All"
            } else {
                active.as_str().eq_ignore_ascii_case(cat)
            }
        };
        category_bar = category_bar.child(
            button()
                .on_press(move || {
                    cx.sym_category.set(SharedString::from(cat));
                    cx.sym_query.set(String::new());
                })
                .accessibility_label(format!("Filter symbols by {cat}"))
                .selected(is_cat_active)
                .cursor(Cursor::Pointer)
                .px(px(6.0))
                .py(px(2.0))
                .rounded(move || theme().radius * 0.5)
                .border_curve(BorderCurve::Continuous)
                .bg(move || {
                    if is_cat_active() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .border_1()
                .border_color(move || {
                    if is_cat_active() {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if is_cat_active() {
                            theme().primary.opacity(0.88)
                        } else {
                            theme().accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(text(cat).text_xs().text_color(move || {
                    if is_cat_active() {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                })),
        );
    }

    let anchor_grant = Rc::clone(&drag_anchor);
    let anchor_move = Rc::clone(&drag_anchor);

    view()
        .test_id("typst-symbols-panel")
        .element_ref(&symbols_pane_ref)
        .flex_col()
        .gap_2()
        // Collapsible Offline Detypify Handwriting Recognizer
        .child(
            view()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded(px(8.0))
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view().flex_row().items_center().gap_1().child(
                        button()
                            .on_press(move || detypify_open.update(|v| *v = !*v))
                            .accessibility_label("Toggle Draw Symbol (Detypify) Handwriting Pad")
                            .cursor(Cursor::Pointer)
                            .flex_1()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .border_curve(BorderCurve::Continuous)
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(icon_view(Icon::Wand, 13.0))
                            .child(
                                text("Draw Symbol (Detypify)")
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground)
                                    .flex_1(),
                            )
                            .child(
                                text(move || if detypify_open.get() { "Hide" } else { "Open" })
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            ),
                    ),
                )
                .child(when(
                    move || detypify_open.get(),
                    move || {
                        let anchor_g = Rc::clone(&anchor_grant);
                        let anchor_m = Rc::clone(&anchor_move);
                        view()
                            .flex_col()
                            .gap_2()
                            .items_center()
                            // 160x160 Interactive Ink Drawing Pad
                            .child(
                                view()
                                    .relative()
                                    .w(px(DETYPIFY_PAD_PX))
                                    .h(px(DETYPIFY_PAD_PX))
                                    .overflow_hidden()
                                    .rounded(px(8.0))
                                    .bg(move || theme().secondary)
                                    .border_1()
                                    .border_color(move || theme().primary)
                                    .claim_touches(TouchClaim::on_start())
                                    .on_responder_grant(move |e: &ResponderEvent| {
                                        let x = e.location.x.0.clamp(2.0, DETYPIFY_PAD_PX - 2.0);
                                        let y = e.location.y.0.clamp(2.0, DETYPIFY_PAD_PX - 2.0);
                                        anchor_g.set((x, y));
                                        strokes.update(|all| {
                                            all.push(vec![(x, y)]);
                                        });
                                    })
                                    .on_responder_move(move |e: &ResponderEvent| {
                                        let (ax, ay) = anchor_m.get();
                                        let x = (ax + e.gesture.delta.x.0)
                                            .clamp(2.0, DETYPIFY_PAD_PX - 2.0);
                                        let y = (ay + e.gesture.delta.y.0)
                                            .clamp(2.0, DETYPIFY_PAD_PX - 2.0);
                                        strokes.update(|all| {
                                            if let Some(current) = all.last_mut() {
                                                let should_push =
                                                    current.last().is_none_or(|&(lx, ly)| {
                                                        let dx = x - lx;
                                                        let dy = y - ly;
                                                        dx * dx + dy * dy >= 6.25
                                                    });
                                                if should_push {
                                                    if let Some(&(lx, ly)) = current.last() {
                                                        let dist_sq =
                                                            (x - lx).powi(2) + (y - ly).powi(2);
                                                        if dist_sq >= 49.0 {
                                                            current.push((
                                                                (lx + x) * 0.5,
                                                                (ly + y) * 0.5,
                                                            ));
                                                        }
                                                    }
                                                    current.push((x, y));
                                                }
                                            }
                                        });
                                    })
                                    .on_responder_release(move |_e: &ResponderEvent| {})
                                    // Subtle crosshair guides
                                    .child(
                                        view()
                                            .absolute()
                                            .top(px(DETYPIFY_PAD_PX * 0.5))
                                            .left_0()
                                            .right_0()
                                            .h(px(1.0))
                                            .bg(move || theme().border.opacity(0.45)),
                                    )
                                    .child(
                                        view()
                                            .absolute()
                                            .left(px(DETYPIFY_PAD_PX * 0.5))
                                            .top_0()
                                            .bottom_0()
                                            .w(px(1.0))
                                            .bg(move || theme().border.opacity(0.45)),
                                    )
                                    // Empty canvas prompt
                                    .child(when(
                                        move || strokes.with(Vec::is_empty),
                                        move || {
                                            view()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .right_0()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    text("Draw math symbol").text_xs().text_color(
                                                        move || theme().muted_foreground,
                                                    ),
                                                )
                                        },
                                    ))
                                    // Rendered visible ink dots
                                    .child(each(
                                        move || detypify_dots.get(),
                                        |(seq, _, _)| *seq,
                                        move |dot_sig, _idx| {
                                            let (_, x, y) = dot_sig.get_untracked();
                                            view()
                                                .absolute()
                                                .left(px((x - 2.25).max(0.0)))
                                                .top(px((y - 2.25).max(0.0)))
                                                .w(px(4.5))
                                                .h(px(4.5))
                                                .rounded(px(3.0))
                                                .bg(move || theme().primary)
                                        },
                                    )),
                            )
                            // Pad Action Row
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(action_button(
                                        "Clear Pad",
                                        ButtonVariant::Secondary,
                                        move || strokes.set(Vec::new()),
                                    ))
                                    .child(action_button("Undo", ButtonVariant::Ghost, move || {
                                        strokes.update(|all| {
                                            let _ = all.pop();
                                        });
                                    }))
                                    .child(view().flex_1())
                                    .child(pill_badge(move || {
                                        let n = strokes.with(Vec::len);
                                        format!("{n} stroke(s)")
                                    })),
                            )
                            // Top-8 Live Recognized Typst Symbol Chips
                            .child(when(
                                move || !detypify_matches.with(Vec::is_empty),
                                move || {
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text("RECOGNIZED SYMBOLS: CLICK TO INSERT")
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(view().flex_row().flex_wrap().gap_1().child(each(
                                            move || detypify_matches.get(),
                                            |item| item.typst_name.clone(),
                                            move |m_sig, _idx| {
                                                let m = m_sig.get_untracked();
                                                let click_ident = m.typst_name.clone();
                                                let svg_ident_cond = m.typst_name.clone();
                                                let svg_ident_view = m.typst_name.clone();
                                                let fallback_ident_cond = m.typst_name.clone();
                                                let tip = format!(
                                                    "{} ({}%)",
                                                    format_symbol_tooltip(
                                                        &m.typst_name,
                                                        &m.description,
                                                        &m.unicode,
                                                    ),
                                                    m.confidence_pct
                                                );
                                                let a11y = format!(
                                                    "Insert recognized {} ({}, {}%)",
                                                    m.typst_name, m.description, m.confidence_pct
                                                );

                                                button()
                                                    .on_press(move || {
                                                        let ident = click_ident.clone();
                                                        cx.recent_symbols.update(|list| {
                                                            list.retain(|e| e != &ident);
                                                            list.insert(0, ident.clone());
                                                            list.truncate(MAX_RECENT_SYMBOLS);
                                                        });
                                                        on_insert_snippet(
                                                            ident,
                                                            "Inserted Detypify symbol",
                                                        );
                                                    })
                                                    .accessibility_label(a11y)
                                                    .tooltip(bar_tooltip(tip))
                                                    .cursor(Cursor::Pointer)
                                                    .px(px(7.0))
                                                    .py(px(4.0))
                                                    .rounded(px(6.0))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .bg(move || theme().secondary)
                                                    .border_1()
                                                    .border_color(move || theme().border)
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .active(|s| s.opacity(0.84))
                                                    .focus_visible(|s| {
                                                        s.outline(px(2.0))
                                                            .outline_color(move || theme().ring)
                                                    })
                                                    .child(when(
                                                        move || {
                                                            svg_cache_ready.get()
                                                                && typst_symbol_svg_data_uri(
                                                                    &svg_ident_cond,
                                                                )
                                                                .is_some()
                                                        },
                                                        move || {
                                                            let svg_uri =
                                                                typst_symbol_svg_data_uri(
                                                                    &svg_ident_view,
                                                                )
                                                                .unwrap_or_default();
                                                            image(svg_uri)
                                                                .w(px(18.0))
                                                                .h(px(17.0))
                                                                .object_fit(ResizeMode::Contain)
                                                                .tint_color(move || {
                                                                    theme().foreground
                                                                })
                                                        },
                                                    ))
                                                    .child(when(
                                                        move || {
                                                            !svg_cache_ready.get()
                                                                || typst_symbol_svg_data_uri(
                                                                    &fallback_ident_cond,
                                                                )
                                                                .is_none()
                                                        },
                                                        move || {
                                                            // Neutral placeholder while SVG cache warms
                                                            // (never display Unicode fallback text).
                                                            view().w(px(18.0)).h(px(17.0))
                                                        },
                                                    ))
                                                    .child(
                                                        text(m.typst_name)
                                                            .text_xs()
                                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                                            .text_color(move || {
                                                                theme().secondary_foreground
                                                            }),
                                                    )
                                                    .child(
                                                        text(format!("{}%", m.confidence_pct))
                                                            .text_size(px(9.5))
                                                            .text_color(move || {
                                                                theme().muted_foreground
                                                            }),
                                                    )
                                            },
                                        )))
                                },
                            ))
                    },
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("MATH & TYPST SYMBOLS"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    if is_grouped_all.get() {
                        format!("{total_catalog} symbols")
                    } else {
                        let (items, total) = filtered_tiles.get();
                        if items.len() < total {
                            format!("{}/{} shown", items.len(), total)
                        } else {
                            format!("{total} match(es)")
                        }
                    }
                })),
        )
        .child(
            // Compact zero-lag Symbol Box Zoom bar (`Ctrl+Wheel` / `Ctrl+/-` / `Ctrl+0`) +
            // live Option A / Option B (`Names: ON` / `Names: OFF`) toggle pill.
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    button()
                        .test_id("typst-symbol-box-decrease")
                        .on_press(move || {
                            let step = i16::try_from(TYPST_SYMBOL_BOX_SIZE_STEP).unwrap_or(6);
                            let next = step_typst_symbol_box_size(
                                cx.symbol_box_size_px.get_untracked(),
                                -step,
                            );
                            on_set_symbol_box_size(next);
                        })
                        .accessibility_label("Shrink Symbol Boxes")
                        .tooltip(bar_tooltip(
                            "Shrink symbol boxes (Ctrl+- or Ctrl+Wheel down)",
                        ))
                        .cursor(Cursor::Pointer)
                        .w(px(22.0))
                        .h(px(22.0))
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_tinted(Icon::Minus, 12.0, move || {
                            theme().foreground
                        })),
                )
                .child(
                    button()
                        .test_id("typst-symbol-box-reset")
                        .on_press(move || on_set_symbol_box_size(TYPST_SYMBOL_BOX_SIZE_DEFAULT))
                        .accessibility_label("Reset Symbol Box Size")
                        .tooltip(bar_tooltip(
                            "Reset symbol box size to 64px (Ctrl+0) | Zoom with Ctrl+Wheel or Ctrl+/-",
                        ))
                        .cursor(Cursor::Pointer)
                        .h(px(22.0))
                        .px(px(6.0))
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().muted)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            text(move || format!("Box {}px", cx.symbol_box_size_px.get()))
                                .text_size(px(10.5))
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    button()
                        .test_id("typst-symbol-box-increase")
                        .on_press(move || {
                            let step = i16::try_from(TYPST_SYMBOL_BOX_SIZE_STEP).unwrap_or(6);
                            let next = step_typst_symbol_box_size(
                                cx.symbol_box_size_px.get_untracked(),
                                step,
                            );
                            on_set_symbol_box_size(next);
                        })
                        .accessibility_label("Expand Symbol Boxes")
                        .tooltip(bar_tooltip(
                            "Expand symbol boxes (Ctrl+= or Ctrl+Wheel up)",
                        ))
                        .cursor(Cursor::Pointer)
                        .w(px(22.0))
                        .h(px(22.0))
                        .items_center()
                        .justify_center()
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(icon_view_tinted(Icon::Plus, 12.0, move || {
                            theme().foreground
                        })),
                )
                .child(
                    text("Ctrl+Wheel / Ctrl+/-")
                        .text_size(px(9.5))
                        .text_color(move || theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(
                    button()
                        .test_id("typst-symbol-names-toggle")
                        .on_press(on_toggle_symbol_show_names)
                        .accessibility_label("Toggle Symbol Names in Typst Studio")
                        .tooltip(bar_tooltip(
                            "Show or hide compact Typst command names beneath each symbol tile",
                        ))
                        .selected(move || cx.symbol_show_names.get())
                        .cursor(Cursor::Pointer)
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(move || theme().radius * 0.5)
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || {
                            if cx.symbol_show_names.get() {
                                theme().primary
                            } else {
                                theme().secondary
                            }
                        })
                        .border_1()
                        .border_color(move || {
                            if cx.symbol_show_names.get() {
                                theme().primary
                            } else {
                                theme().border
                            }
                        })
                        .hover(move |s| {
                            s.bg(move || {
                                if cx.symbol_show_names.get() {
                                    theme().primary.opacity(0.88)
                                } else {
                                    theme().accent
                                }
                            })
                        })
                        .active(|s| s.opacity(0.84))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(
                            text(move || {
                                if cx.symbol_show_names.get() {
                                    "Names: ON"
                                } else {
                                    "Names: OFF"
                                }
                            })
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || {
                                if cx.symbol_show_names.get() {
                                    theme().primary_foreground
                                } else {
                                    theme().secondary_foreground
                                }
                            }),
                        ),
                ),
        )
        .child(search_input(
            symbol_search_placeholder(),
            cx.sym_query,
            move |_| {},
        ))
        .child(category_bar)
        // Official Tinymist stacked category sections when viewing "All" with empty search query,
        // streamed progressively across frames so opening Typst Studio stays instantaneously responsive.
        .child(when(
            move || is_grouped_all.get(),
            move || {
                let total_sections = SYMBOL_CATEGORIES.len();
                let mounted = signal(INITIAL_MOUNTED_SYMBOL_SECTIONS.min(total_sections));
                let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
                let alive_cleanup = std::sync::Arc::clone(&alive);
                cleanup(move || {
                    alive_cleanup.store(false, std::sync::atomic::Ordering::Release);
                });
                spawn(async move {
                    while alive.load(std::sync::atomic::Ordering::Acquire) {
                        if mounted.get_untracked() >= total_sections {
                            break;
                        }
                        next_frame().await;
                        if !alive.load(std::sync::atomic::Ordering::Acquire) {
                            break;
                        }
                        mounted.update(|n| {
                            *n = (*n + SYMBOL_SECTIONS_PER_FRAME).min(total_sections);
                        });
                    }
                });

                view().flex_col().gap_3().w_full().child(each(
                    move || SYMBOL_CATEGORIES[..mounted.get()].to_vec(),
                    |cat| *cat,
                    move |cat_sig, _idx| {
                        let category = cat_sig.get_untracked();
                        let items: Vec<SymbolTileItem> = symbols_by_category(category)
                            .into_iter()
                            .map(SymbolTileItem::from_symbol)
                            .collect();
                        let count = items.len();
                        let mut grid = view().flex_row().flex_wrap().gap(px(4.0)).w_full();
                        for item in items {
                            grid = grid.child(symbol_tile_view(
                                cx,
                                svg_cache_ready,
                                tile_geom,
                                item,
                                on_insert_snippet,
                            ));
                        }
                        view()
                            .flex_col()
                            .gap_1()
                            .w_full()
                            .child(
                                view()
                                    .test_id(&symbol_category_section_test_id(category))
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .pt(px(2.0))
                                    .pb(px(2.0))
                                    .border_b_1()
                                    .border_color(move || theme().border.opacity(0.6))
                                    .child(
                                        text(category)
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(view().flex_1())
                                    .child(
                                        text(format!("{count}"))
                                            .text_size(px(10.0))
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(grid)
                    },
                ))
            },
        ))
        // Empty state for filtered category / search / Recent view.
        .child(when(
            move || !is_grouped_all.get() && filtered_tiles.with(|(items, _)| items.is_empty()),
            move || {
                view()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || {
                            if cx
                                .sym_category
                                .get()
                                .as_str()
                                .eq_ignore_ascii_case("Recent")
                                && cx.sym_query.get().trim().is_empty()
                            {
                                "Click any math symbol to build your Recent history."
                            } else {
                                "No matching Typst symbols found."
                            }
                        })
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        // Filtered category / search / Recent grid.
        .child(when(
            move || !is_grouped_all.get() && filtered_tiles.with(|(items, _)| !items.is_empty()),
            move || {
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.0))
                    .w_full()
                    .child(each(
                        move || filtered_tiles.get().0,
                        |item| item.typst_name.clone(),
                        move |sym_sig, _idx| {
                            let tile = sym_sig.get_untracked();
                            symbol_tile_view(cx, svg_cache_ready, tile_geom, tile, on_insert_snippet)
                        },
                    ))
            },
        ))
}

/// Renders one zero-lag Math & Typst symbol tile backed strictly by compiled Typst SVG glyphs
/// (`New Computer Modern Math`, never raw Unicode text). Resizing the box (`symbol_box_size_px`),
/// changing glyph fill (`symbol_fill_pct`), or toggling compact labels (`symbol_show_names`)
/// updates only lightweight reactive properties on the already-mounted node.
fn symbol_tile_view(
    cx: TypstStudioContext,
    svg_cache_ready: Signal<bool>,
    tile_geom: Memo<SymbolTileGeometry>,
    tile: SymbolTileItem,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let a11y = format!("Insert {} ({})", tile.typst_name, tile.description);
    let tile_test_id = format!("symbol-tile-{}", tile.typst_name);
    let tip = tile.tooltip;
    let svg_ident = tile.typst_name.clone();
    let ident_for_click = tile.typst_name;
    let short_name = tile.short_name;

    button()
        .test_id(&tile_test_id)
        .on_press(move || {
            let ident = ident_for_click.clone();
            cx.recent_symbols.update(|list| {
                list.retain(|existing| existing != &ident);
                list.insert(0, ident.clone());
                list.truncate(MAX_RECENT_SYMBOLS);
            });
            on_insert_snippet(ident, "Inserted Typst symbol");
        })
        .accessibility_label(a11y)
        .tooltip(bar_tooltip(tip))
        .cursor(Cursor::Pointer)
        .w(move || px(tile_geom.get().tile_w))
        .h(move || px(tile_geom.get().tile_h))
        .px(px(1.0))
        .py(px(1.0))
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(0.5))
        .overflow_hidden()
        .rounded(move || theme().radius * 0.6)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w_full()
                .flex_1()
                .items_center()
                .justify_center()
                .child(
                    image(move || {
                        if svg_cache_ready.get() {
                            typst_symbol_svg_data_uri(&svg_ident).unwrap_or(EMPTY_TILE_SVG_URI)
                        } else {
                            EMPTY_TILE_SVG_URI
                        }
                    })
                    .w(move || px(tile_geom.get().svg_w))
                    .h(move || px(tile_geom.get().svg_h))
                    .object_fit(ResizeMode::Contain)
                    .tint_color(move || theme().foreground),
                ),
        )
        .child(when(
            move || cx.symbol_show_names.get(),
            move || {
                text(short_name.clone())
                    .w_full()
                    .text_center()
                    .number_of_lines(1)
                    .text_size(move || px(tile_geom.get().label_font_px))
                    .line_height(move || px(tile_geom.get().label_line_h))
                    .text_color(move || theme().muted_foreground)
            },
        ))
}

/// Ensures standalone Unicode combining diacritic marks (e.g. `hat`, `tilde`, `vec`, `dot`)
/// render centered on a dotted-circle base (`◌`) in utility tests.
#[cfg(test)]
fn display_symbol_glyph(unicode: &str) -> String {
    let trimmed = unicode.trim();
    if let Some(first) = trimmed.chars().next()
        && is_combining_mark(first)
    {
        return format!("\u{25CC}{trimmed}");
    }
    trimmed.to_owned()
}

#[cfg(test)]
const fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// Returns the index of the heading enclosing 1-based `cursor_line` (the last heading whose
/// 1-based `line <= cursor_line`).
#[must_use]
fn find_active_heading_index(headings: &[OutlineHeading], cursor_line: u32) -> Option<usize> {
    let target = usize::try_from(cursor_line.max(1)).unwrap_or(1);
    let mut active = None;
    for (idx, h) in headings.iter().enumerate() {
        if h.line <= target {
            active = Some(idx);
        } else {
            break;
        }
    }
    active
}

/// Extracts a 1-based `(line, col)` location from a formatted diagnostic line such as
/// `"[Error] L12:5 unknown variable"` or `"L8 something failed"`.
#[must_use]
fn parse_diagnostic_line_col(raw: &str) -> Option<(u32, u32)> {
    for token in raw.split_whitespace() {
        let stripped = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':');
        if let Some(rest) = stripped.strip_prefix('L') {
            if let Some((l_str, c_str)) = rest.split_once(':') {
                if let Ok(line) = l_str.parse::<u32>() {
                    let col = c_str.parse::<u32>().unwrap_or(1).max(1);
                    return Some((line.max(1), col));
                }
            } else if let Ok(line) = rest.parse::<u32>() {
                return Some((line.max(1), 1));
            }
        }
    }
    None
}

/// Tab 2: Document Metrics, Active-Heading Outline, `<label>` / `@ref`, `@bibkey` & Diagnostics.
fn outline_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_jump_to_line: impl Fn(u32, u32) + Copy + 'static,
    on_open_preview: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let metrics = computed(move || {
        let src = cx.buffer_text.get();
        let page_count = cx.live_state.with(|s| s.pages.len());
        compute_typst_document_metrics(&src, page_count)
    });
    let headings = computed(move || extract_typst_outline(&cx.buffer_text.get()));
    let active_heading_idx = computed(move || {
        let list = headings.get();
        find_active_heading_index(&list, cx.current_cursor_line.get())
    });
    let labels_index = computed(move || extract_typst_labels(&cx.buffer_text.get()));
    let diag_items = computed(move || {
        cx.live_state.with(|s| {
            s.diagnostic_lines
                .iter()
                .enumerate()
                .take(24)
                .map(|(idx, raw)| (idx, raw.clone(), parse_diagnostic_line_col(raw)))
                .collect::<Vec<_>>()
        })
    });

    view()
        .flex_col()
        .gap_2()
        .child(section_label("DOCUMENT METRICS"))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(metric_tile("Words", move || {
                    metrics.get().word_count.to_string()
                }))
                .child(metric_tile("Pages", move || {
                    metrics.get().page_count.to_string()
                }))
                .child(metric_tile("Headings", move || {
                    metrics.get().heading_count.to_string()
                }))
                .child(metric_tile("Labels", move || {
                    metrics.get().label_count.to_string()
                }))
                .child(metric_tile("Refs", move || {
                    metrics.get().reference_count.to_string()
                }))
                .child(metric_tile("Build", move || {
                    cx.live_state.with(|s| format!("{}ms", s.compile_time_ms))
                })),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("HEADINGS OUTLINE"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    format!("L{}", cx.current_cursor_line.get().max(1))
                })),
        )
        .child(when(
            move || headings.with(Vec::is_empty),
            move || {
                text("No Typst headings (= Title) in active buffer.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || headings.get().into_iter().enumerate().collect::<Vec<_>>(),
            |(idx, h)| (*idx, h.line, h.title.clone()),
            move |entry_sig, _idx| {
                let (row_idx, heading) = entry_sig.get_untracked();
                let target_line = u32::try_from(heading.line).unwrap_or(1).max(1);
                let indent_px = ((heading.level.saturating_sub(1)).min(4) as f32) * 10.0;
                let level_marker = "=".repeat(heading.level.min(4));
                let line_badge = format!("L{}", heading.line);
                let title_display = heading.title;
                let a11y = format!("Jump to heading {title_display} at {line_badge}");
                let is_active = move || active_heading_idx.get() == Some(row_idx);

                button()
                    .on_press(move || on_jump_to_line(target_line, 1))
                    .accessibility_label(a11y)
                    .selected(is_active)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .border_1()
                    .border_color(move || {
                        if is_active() {
                            theme().primary
                        } else {
                            theme().border.opacity(0.0)
                        }
                    })
                    .hover(|s| s.bg(move || theme().accent))
                    .selected_style(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(view().w(px(indent_px)))
                    .child(
                        text(level_marker)
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().primary),
                    )
                    .child(
                        text(title_display)
                            .text_xs()
                            .style_when(is_active, |s| s.font_weight(FontWeight::SEMIBOLD))
                            .text_color(move || {
                                if is_active() {
                                    theme().accent_foreground
                                } else {
                                    theme().foreground
                                }
                            })
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(line_badge))
            },
        )))
        .child(section_label("LABELS (<label>): CLICK TO INSERT @ref"))
        .child(when(
            move || labels_index.with(|idx| idx.definitions.is_empty()),
            move || {
                text("No <label> definitions found.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || {
                labels_index
                    .get()
                    .definitions
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<_>>()
            },
            |(idx, def)| (*idx, def.name.clone(), def.line),
            move |def_sig, _idx| {
                let (_, def) = def_sig.get_untracked();
                let insert_ref = format!("@{}", def.name);
                let display = format!("<{}>", def.name);
                let line_label = format!("L{}", def.line);

                button()
                    .on_press(move || {
                        on_insert_snippet(insert_ref.clone(), "Inserted @label reference");
                    })
                    .accessibility_label(format!("Insert reference @{}", def.name))
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(display)
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(line_label))
            },
        )))
        .child(section_label("REFERENCES (@ref)"))
        .child(when(
            move || labels_index.with(|idx| idx.references.is_empty()),
            move || {
                text("No @ref usages found.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || {
                labels_index
                    .get()
                    .references
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<_>>()
            },
            |(idx, r)| (*idx, r.name.clone(), r.line),
            move |ref_sig, _idx| {
                let (_, usage) = ref_sig.get_untracked();
                let target_line = u32::try_from(usage.line).unwrap_or(1).max(1);
                button()
                    .on_press(move || on_jump_to_line(target_line, 1))
                    .accessibility_label(format!("Jump to @{} at line {}", usage.name, usage.line))
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(format!("@{}", usage.name))
                            .text_xs()
                            .font_family(DEFAULT_CODE_FONT_STACK)
                            .text_color(move || theme().muted_foreground)
                            .min_w(px(0.0))
                            .flex_1(),
                    )
                    .child(pill_badge(format!("L{}", usage.line)))
            },
        )))
        // Bibliography Citations (@bibkey)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("BIBLIOGRAPHY CITATIONS (@bibkey)"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    format!("{} ref(s)", cx.bib_entries.with(Vec::len))
                })),
        )
        .child(when(
            move || cx.bib_entries.with(Vec::is_empty),
            move || {
                text("No .bib or Hayagriva bibliography entries loaded.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || cx.bib_entries.get(),
            |entry| entry.key.clone(),
            move |bib_sig, _idx| {
                let entry = bib_sig.get_untracked();
                let cite_text = format!("@{}", entry.key);
                let key_display = cite_text.clone();
                let subtitle = build_bib_subtitle(&entry);
                let year_badge = entry
                    .year
                    .clone()
                    .unwrap_or_else(|| entry.entry_type.clone());
                let a11y = format!("Insert citation @{}", entry.key);

                button()
                    .on_press(move || {
                        on_insert_snippet(cite_text.clone(), "Inserted bibliography citation");
                    })
                    .accessibility_label(a11y)
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_col()
                    .items_start()
                    .gap(px(2.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.84))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(key_display)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().primary)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(pill_badge(year_badge)),
                    )
                    .child(
                        text(subtitle)
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        )))
        // Clickable Compiler Diagnostics
        .child(section_label("DIAGNOSTICS: CLICK TO JUMP"))
        .child(
            view()
                .p_2()
                .gap_1()
                .rounded(px(8.0))
                .bg(move || theme().background)
                .border_1()
                .border_color(move || {
                    cx.live_state.with(|s| {
                        if s.error_text.is_some() || !s.diagnostic_lines.is_empty() {
                            theme().destructive
                        } else {
                            theme().border
                        }
                    })
                })
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(when(
                            move || {
                                cx.live_state.with(|s| {
                                    s.error_text.is_none() && s.diagnostic_lines.is_empty()
                                })
                            },
                            move || icon_view(Icon::FileCheck, 14.0),
                        ))
                        .child(when(
                            move || {
                                cx.live_state.with(|s| {
                                    s.error_text.is_some() || !s.diagnostic_lines.is_empty()
                                })
                            },
                            move || icon_view(Icon::AlertTriangle, 14.0),
                        ))
                        .child(
                            text(move || {
                                cx.live_state.with(|s| {
                                    if !s.diagnostic_lines.is_empty() {
                                        format!("{} diagnostic(s)", s.diagnostic_lines.len())
                                    } else if s.error_text.is_some() {
                                        "Compilation error".to_owned()
                                    } else {
                                        "No diagnostics | clean build".to_owned()
                                    }
                                })
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                        ),
                )
                .child(when(
                    move || !diag_items.with(Vec::is_empty),
                    move || {
                        view().flex_col().gap_1().child(each(
                            move || diag_items.get(),
                            |(idx, line, _)| (*idx, line.clone()),
                            move |row_sig, _idx| {
                                let (_, raw, loc) = row_sig.get_untracked();
                                let loc_label = loc
                                    .map_or_else(|| "Doc".to_owned(), |(l, c)| format!("L{l}:{c}"));
                                let a11y = format!("Jump to diagnostic {raw}");

                                button()
                                    .on_press(move || {
                                        if let Some((line, col)) = loc {
                                            on_jump_to_line(line, col);
                                        } else {
                                            on_open_preview();
                                        }
                                    })
                                    .accessibility_label(a11y)
                                    .cursor(Cursor::Pointer)
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .flex_row()
                                    .items_start()
                                    .gap_2()
                                    .bg(move || theme().secondary)
                                    .hover(|s| s.bg(move || theme().accent))
                                    .active(|s| s.opacity(0.84))
                                    .focus_visible(|s| {
                                        s.outline(px(2.0)).outline_color(move || theme().ring)
                                    })
                                    .child(pill_badge(loc_label))
                                    .child(
                                        text(raw)
                                            .text_xs()
                                            .font_family(DEFAULT_CODE_FONT_STACK)
                                            .text_color(move || theme().destructive)
                                            .min_w(px(0.0))
                                            .flex_1(),
                                    )
                            },
                        ))
                    },
                ))
                .child(when(
                    move || {
                        cx.live_state
                            .with(|s| s.diagnostic_lines.is_empty() && s.error_text.is_some())
                    },
                    move || {
                        button()
                            .on_press(move || {
                                let parsed = cx.live_state.with_untracked(|s| {
                                    s.error_text.as_deref().and_then(parse_diagnostic_line_col)
                                });
                                if let Some((line, col)) = parsed {
                                    on_jump_to_line(line, col);
                                } else {
                                    on_open_preview();
                                }
                            })
                            .accessibility_label("Jump to compilation error")
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .border_curve(BorderCurve::Continuous)
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(
                                text(move || {
                                    cx.live_state
                                        .with(|s| s.error_text.clone().unwrap_or_default())
                                })
                                .text_xs()
                                .font_family(DEFAULT_CODE_FONT_STACK)
                                .text_color(move || theme().destructive),
                            )
                    },
                )),
        )
}

fn build_bib_subtitle(entry: &BibEntry) -> String {
    let title = entry.title.as_deref().map(str::trim).unwrap_or("");
    let author = entry.authors.first().map(String::as_str).unwrap_or("");
    match (author.is_empty(), title.is_empty()) {
        (false, false) => format!("{author}: {}", truncate_label(title, 54)),
        (true, false) => truncate_label(title, 64),
        (false, true) => author.to_owned(),
        (true, true) => format!("@{}", entry.entry_type),
    }
}

/// Tab 3: Searchable Typst Command Reference & Help Explorer.
fn docs_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let entries = computed(move || {
        let query = cx.docs_query.get();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            typst_command_catalog()
                .iter()
                .take(MAX_DOC_CARDS)
                .map(DocCardItem::from_entry)
                .collect::<Vec<_>>()
        } else {
            complete_typst_prefix(trimmed, MAX_DOC_CARDS)
                .into_iter()
                .map(DocCardItem::from_entry)
                .collect::<Vec<_>>()
        }
    });

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("TYPST COMMAND DOCS"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    format!("{} shown", entries.with(Vec::len))
                })),
        )
        .child(search_input(
            "Search commands (#set, #table, #figure)...",
            cx.docs_query,
            move |_| {},
        ))
        .child(when(
            move || entries.with(Vec::is_empty),
            move || {
                text("No matching Typst commands found.")
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(view().flex_col().gap_2().child(each(
            move || entries.get(),
            |item| item.name.clone(),
            move |doc_sig, _idx| {
                let doc = doc_sig.get_untracked();
                let insert_text = if doc.insert_text.is_empty() {
                    doc.example.clone()
                } else {
                    doc.insert_text.clone()
                };

                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(doc.name)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(pill_badge(doc.kind))
                            .child(view().flex_1())
                            .child(action_button(
                                "Insert",
                                ButtonVariant::Secondary,
                                move || {
                                    on_insert_snippet(
                                        insert_text.clone(),
                                        "Inserted Typst command",
                                    );
                                },
                            )),
                    )
                    .child(
                        view()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(move || theme().muted)
                            .child(
                                text(doc.signature)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().foreground),
                            ),
                    )
                    .child(
                        text(doc.summary)
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(move || theme().secondary)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(
                                text(doc.example)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().secondary_foreground),
                            ),
                    )
            },
        )))
}

/// Tab 4: Discovered Workspace / Tinymist `@preview` & `@local` Packages + Curated Template Gallery.
fn templates_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_replace_buffer: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let pkg_query: Signal<String> = signal(String::new());

    let filtered_packages = computed(move || {
        let q = pkg_query.get().trim().to_ascii_lowercase();
        cx.packages.with(|pkgs| {
            let mut rows = Vec::new();
            for (ns_raw, name, versions) in pkgs {
                let ns = ns_raw.trim_start_matches('@');
                let latest = versions
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "0.1.0".to_owned());
                let spec_display = format!("@{ns}/{name}:{latest}");
                if !q.is_empty()
                    && !name.to_ascii_lowercase().contains(&q)
                    && !ns.to_ascii_lowercase().contains(&q)
                    && !spec_display.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                let import_snippet = format!("#import \"{spec_display}\": *\n");
                rows.push(PackageRowItem {
                    key: format!("{ns}/{name}"),
                    namespace: format!("@{ns}"),
                    name: name.clone(),
                    latest_version: latest,
                    version_count: versions.len().max(1),
                    spec_display,
                    import_snippet,
                });
                if rows.len() >= MAX_PACKAGE_ROWS {
                    break;
                }
            }
            (rows, pkgs.len())
        })
    });

    let gallery: Vec<TemplateCardItem> = typst_template_gallery()
        .iter()
        .map(TemplateCardItem::from_spec)
        .collect();
    let count = gallery.len();

    view()
        .flex_col()
        .gap_2()
        // Discovered Workspace / Tinymist Packages Section
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("WORKSPACE & TINYMIST PACKAGES"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    let (shown, total) = filtered_packages.get();
                    if shown.len() < total {
                        format!("{}/{}", shown.len(), total)
                    } else {
                        format!("{total} pkg(s)")
                    }
                })),
        )
        .child(search_input(
            "Filter @preview & @local packages...",
            pkg_query,
            move |_| {},
        ))
        .child(when(
            move || filtered_packages.with(|(rows, _)| rows.is_empty()),
            move || {
                view()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || {
                            if cx.packages.with(Vec::is_empty) {
                                "No cached @preview or @local Typst packages detected yet."
                            } else {
                                "No matching packages found."
                            }
                        })
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || filtered_packages.get().0,
            |pkg| pkg.key.clone(),
            move |pkg_sig, _idx| {
                let pkg = pkg_sig.get_untracked();
                let snippet = pkg.import_snippet;
                let ver_pill = if pkg.version_count > 1 {
                    format!("v{} ({} vers)", pkg.latest_version, pkg.version_count)
                } else {
                    format!("v{}", pkg.latest_version)
                };

                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(icon_view(Icon::Package, 13.0))
                            .child(
                                text(pkg.name)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(pill_badge(pkg.namespace))
                            .child(pill_badge(ver_pill)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(pkg.spec_display)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().primary)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(action_button(
                                "Insert #import",
                                ButtonVariant::Secondary,
                                move || {
                                    on_insert_snippet(
                                        snippet.clone(),
                                        "Inserted Typst package #import",
                                    );
                                },
                            )),
                    )
            },
        )))
        // Curated Starter Template Gallery
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .pt_1()
                .child(section_label("CURATED STARTER TEMPLATES"))
                .child(view().flex_1())
                .child(pill_badge(format!("{count} templates"))),
        )
        .child(view().flex_col().gap_2().child(each(
            move || gallery.clone(),
            |tpl| tpl.id.clone(),
            move |tpl_sig, _idx| {
                let tpl = tpl_sig.get_untracked();
                let import_snippet = tpl.import_snippet;
                let starter_document = tpl.starter_document;

                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(tpl.name)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(pill_badge(tpl.category)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(icon_view(Icon::Package, 12.0))
                            .child(
                                text(tpl.package_spec)
                                    .text_xs()
                                    .font_family(DEFAULT_CODE_FONT_STACK)
                                    .text_color(move || theme().primary),
                            ),
                    )
                    .child(
                        text(tpl.description)
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .pt_1()
                            .child(action_button(
                                "Insert #import",
                                ButtonVariant::Secondary,
                                move || {
                                    on_insert_snippet(
                                        import_snippet.clone(),
                                        "Inserted Typst package #import",
                                    );
                                },
                            ))
                            .child(action_button(
                                "Use Starter",
                                ButtonVariant::Primary,
                                move || {
                                    on_replace_buffer(
                                        starter_document.clone(),
                                        "Loaded Typst starter template",
                                    );
                                },
                            )),
                    )
            },
        )))
}

/// Tab 5: Live Project & System Font Explorer (`"Ag"`) with Live Typeface Specimens.
fn fonts_tab_view(
    cx: TypstStudioContext,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
    on_refresh_fonts: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let filtered_project_fonts = computed(move || {
        let query = cx.fonts_query.get().trim().to_ascii_lowercase();
        cx.project_fonts.with(|fonts| {
            let matches: Vec<String> = fonts
                .iter()
                .filter(|f| query.is_empty() || f.to_ascii_lowercase().contains(&query))
                .cloned()
                .collect();
            (matches, fonts.len())
        })
    });

    let filtered_system_fonts = computed(move || {
        let query = cx.fonts_query.get().trim().to_ascii_lowercase();
        let project_set: HashSet<String> = cx
            .project_fonts
            .with(|pf| pf.iter().map(|s| s.to_ascii_lowercase()).collect());
        cx.available_fonts.with(|fonts| {
            let matches: Vec<String> = fonts
                .iter()
                .filter(|f| !project_set.contains(&f.to_ascii_lowercase()))
                .filter(|f| query.is_empty() || f.to_ascii_lowercase().contains(&query))
                .take(MAX_FONT_ROWS)
                .cloned()
                .collect();
            (matches, fonts.len())
        })
    });

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("FONTS EXPLORER (Ag)"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    let (_, proj_total) = filtered_project_fonts.get();
                    let (_, sys_total) = filtered_system_fonts.get();
                    format!("{} proj | {} sys", proj_total, sys_total)
                })),
        )
        .child(action_button(
            "Refresh Fonts",
            ButtonVariant::Secondary,
            on_refresh_fonts,
        ))
        .child(search_input(
            "Filter project & system fonts...",
            cx.fonts_query,
            move |_| {},
        ))
        // Project Fonts Section (.ttf/.otf/.ttc inside workspace)
        .child(when(
            move || !filtered_project_fonts.with(|(list, _)| list.is_empty()),
            move || {
                view()
                    .flex_col()
                    .gap_1()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(section_label("PROJECT FONTS"))
                            .child(view().flex_1())
                            .child(pill_badge(move || {
                                format!(
                                    "{} workspace",
                                    filtered_project_fonts.with(|(list, _)| list.len())
                                )
                            })),
                    )
                    .child(each(
                        move || filtered_project_fonts.get().0,
                        |font_name| format!("proj:{font_name}"),
                        move |font_sig, _idx| {
                            let font_name = font_sig.get_untracked();
                            font_specimen_row(font_name, true, on_insert_snippet)
                        },
                    ))
            },
        ))
        // System Fonts Section
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("SYSTEM FONTS"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    let (shown, total) = filtered_system_fonts.get();
                    if shown.len() < total {
                        format!("{}/{}", shown.len(), total)
                    } else {
                        format!("{total} font(s)")
                    }
                })),
        )
        .child(when(
            move || {
                filtered_system_fonts.with(|(list, _)| list.is_empty())
                    && filtered_project_fonts.with(|(list, _)| list.is_empty())
            },
            move || {
                view()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("No fonts loaded yet. Click Refresh Fonts to query typst fonts.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || filtered_system_fonts.get().0,
            |font_name| format!("sys:{font_name}"),
            move |font_sig, _idx| {
                let font_name = font_sig.get_untracked();
                font_specimen_row(font_name, false, on_insert_snippet)
            },
        )))
}

/// Renders one clickable live-specimen font row showing the font name and `"Ag  AaBbCc 0123"`
/// rendered directly in `.font_family(font_name)`.
fn font_specimen_row(
    font_name: String,
    is_project: bool,
    on_insert_snippet: impl Fn(String, &'static str) + Copy + 'static,
) -> impl IntoElement {
    let click_name = font_name.clone();
    let family_for_title = font_name.clone();
    let family_for_specimen = font_name.clone();
    let a11y = format!("Insert #set text(font: \"{font_name}\")");

    button()
        .on_press(move || {
            let snippet = format!("#set text(font: \"{click_name}\")\n");
            on_insert_snippet(snippet, "Inserted Typst font rule");
        })
        .accessibility_label(a11y)
        .cursor(Cursor::Pointer)
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .flex_col()
        .items_start()
        .gap(px(2.0))
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(font_name)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_family(family_for_title)
                        .text_color(move || theme().foreground)
                        .min_w(px(0.0))
                        .flex_1(),
                )
                .child(when(move || is_project, move || pill_badge("Project")))
                .child(
                    text("Apply")
                        .text_size(px(10.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            text("Ag  AaBbCc 0123")
                .text_sm()
                .font_family(family_for_specimen)
                .text_color(move || theme().muted_foreground),
        )
}

/// Tab 6: Full Tinymist Export, Profiling & Build Hub.
#[allow(clippy::too_many_arguments)]
fn export_tab_view(
    cx: TypstStudioContext,
    on_export: impl Fn(TypstExportAction) + Copy + 'static,
    on_format_doc: impl Fn() + Copy + 'static,
    on_toggle_pin_main: impl Fn() + Copy + 'static,
    on_clear_cache: impl Fn() + Copy + 'static,
    on_compile_now: impl Fn() + Copy + 'static,
    on_open_settings: impl Fn() + Copy + 'static,
    on_studio_action: impl Fn(TypstStudioAction) + Copy + 'static,
) -> impl IntoElement {
    let mut export_grid = view().flex_row().flex_wrap().gap_1();
    for action in TypstExportAction::ALL {
        export_grid = export_grid.child(action_button(
            action.label(),
            ButtonVariant::Secondary,
            move || on_export(action),
        ));
    }

    view()
        .flex_col()
        .gap_2()
        .child(section_label("EXPORT DOCUMENT (TINYMIST)"))
        .child(export_grid)
        .child(action_button(
            "Custom Export Options...",
            ButtonVariant::Primary,
            move || on_studio_action(TypstStudioAction::OpenExportModal),
        ))
        .child(action_button(
            "Profile Document (Speedscope)",
            ButtonVariant::Secondary,
            move || on_studio_action(TypstStudioAction::ProfileDocument),
        ))
        .child(section_label("BUILD & WORKSPACE ACTIONS"))
        .child(action_button(
            "Compile Now",
            ButtonVariant::Primary,
            on_compile_now,
        ))
        .child(action_button(
            "Format Document (typstyle)",
            ButtonVariant::Secondary,
            on_format_doc,
        ))
        .child(action_button(
            move || {
                if cx.pinned_main.with(Option::is_some) {
                    "Unpin Main File"
                } else {
                    "Pin Main File"
                }
            },
            ButtonVariant::Secondary,
            on_toggle_pin_main,
        ))
        .child(action_button(
            "Clear Tinymist Cache",
            ButtonVariant::Ghost,
            on_clear_cache,
        ))
        .child(action_button(
            "Configure Typst / Tinymist Paths",
            ButtonVariant::Ghost,
            on_open_settings,
        ))
        .child(section_label("PREVIEW MODE"))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(compact_icon_action(
                    Icon::Moon,
                    "Dark Preview",
                    "Toggle Dark Mode Preview",
                    move || cx.preview_dark.get(),
                    move || cx.preview_dark.update(|v| *v = !*v),
                ))
                .child(compact_icon_action(
                    Icon::Presentation,
                    "Slide Mode",
                    "Toggle Slide Preview Mode",
                    move || cx.slide_mode.get(),
                    move || cx.slide_mode.update(|v| *v = !*v),
                )),
        )
        .child(section_label("TOOLCHAIN STATUS"))
        .child(
            view()
                .p_2()
                .gap_1()
                .rounded(px(8.0))
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().border)
                .flex_col()
                .child(kv_row("typst", move || {
                    cx.live_state.with(|s| {
                        s.detected_typst.as_ref().map_or_else(
                            || "Not detected".to_owned(),
                            |t| t.version.clone().unwrap_or_else(|| "Detected".to_owned()),
                        )
                    })
                }))
                .child(kv_row("tinymist lsp", move || {
                    cx.live_state
                        .with(|s| match (&s.detected_tinymist, s.tinymist_pid) {
                            (Some(_), Some(pid)) => format!("PID {pid}"),
                            (Some(t), None) => {
                                t.version.clone().unwrap_or_else(|| "Detected".to_owned())
                            }
                            (None, _) => "Not detected".to_owned(),
                        })
                }))
                .child(kv_row("Pinned Main", move || {
                    cx.pinned_main
                        .get()
                        .unwrap_or_else(|| "Auto (active file)".to_owned())
                })),
        )
}

/// Tab 7: Local Inline Review Comments & Document Snapshot History.
fn review_tab_view(
    cx: TypstStudioContext,
    on_jump_to_line: impl Fn(u32, u32) + Copy + 'static,
    on_studio_action: impl Fn(TypstStudioAction) + Copy + 'static,
) -> impl IntoElement {
    let snapshot_rows = computed(move || {
        let current_buf = cx.buffer_text.get();
        cx.snapshots.with(|snaps| {
            snaps
                .iter()
                .map(|snap| {
                    let diff = SnapshotHistoryStore::diff_against(snap, &current_buf);
                    (
                        snap.id,
                        snap.label.clone(),
                        snap.timestamp_unix_s,
                        snap.line_count,
                        diff.added_lines,
                        diff.removed_lines,
                    )
                })
                .collect::<Vec<_>>()
        })
    });

    view()
        .flex_col()
        .gap_2()
        // Review Comments Section
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(section_label("REVIEW COMMENTS"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    cx.review_comments.with(|list| {
                        let open = list.iter().filter(|c| !c.resolved).count();
                        format!("{open} open / {}", list.len())
                    })
                })),
        )
        .child(action_button(
            "Add Comment on Selection",
            ButtonVariant::Primary,
            move || on_studio_action(TypstStudioAction::AddCommentOnSelection),
        ))
        .child(when(
            move || cx.review_comments.with(Vec::is_empty),
            move || {
                view()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("No review comments on this file yet. Select text in the editor and click Add Comment on Selection.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_col().gap_2().child(each(
            move || cx.review_comments.get(),
            |c| (c.id.clone(), c.resolved, c.replies.len()),
            move |comment_sig, _idx| {
                let c = comment_sig.get_untracked();
                let jump_line = c.start_line.saturating_add(1);
                let jump_col = c.start_col.saturating_add(1);
                let line_badge = if c.end_line > c.start_line {
                    format!("L{}-L{}", c.start_line + 1, c.end_line + 1)
                } else {
                    format!("L{}", c.start_line + 1)
                };
                let id_for_reply = c.id.clone();
                let id_for_resolve = c.id.clone();
                let id_for_delete = c.id.clone();
                let next_resolved = !c.resolved;
                let resolve_label = if c.resolved { "Reopen" } else { "Resolve" };
                let has_quote = !c.quote.trim().is_empty();
                let quote_preview = truncate_label(c.quote.trim(), 90);
                let replies = c.replies.clone();
                let has_replies = !replies.is_empty();
                let is_resolved = c.resolved;

                let line_badge_for_quote = line_badge.clone();
                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || {
                        if is_resolved {
                            theme().border
                        } else {
                            theme().primary.opacity(0.6)
                        }
                    })
                    .flex_col()
                    // Clickable header: author + line badge (jumps to line)
                    .child(
                        button()
                            .on_press(move || on_jump_to_line(jump_line, jump_col))
                            .accessibility_label(format!(
                                "Jump to review comment at {line_badge}"
                            ))
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .border_curve(BorderCurve::Continuous)
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.84))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .child(pill_badge(line_badge))
                            .child(
                                text(c.author)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(when(
                                move || is_resolved,
                                move || pill_badge("Resolved"),
                            )),
                    )
                    // Quoted selection excerpt (click to jump)
                    .child(when(
                        move || has_quote,
                        move || {
                            let q = quote_preview.clone();
                            let quote_a11y =
                                format!("Jump to quoted excerpt at {line_badge_for_quote}");
                            button()
                                .on_press(move || on_jump_to_line(jump_line, jump_col))
                                .accessibility_label(quote_a11y)
                                .cursor(Cursor::Pointer)
                                .w_full()
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || theme().primary.opacity(0.08))
                                .border_1()
                                .border_color(move || theme().primary.opacity(0.38))
                                .hover(|s| s.bg(move || theme().accent))
                                .active(|s| s.opacity(0.84))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .child(
                                    text(q)
                                        .text_xs()
                                        .font_family(DEFAULT_CODE_FONT_STACK)
                                        .text_color(move || theme().muted_foreground),
                                )
                        },
                    ))
                    // Comment body
                    .child(
                        text(c.body)
                            .text_xs()
                            .text_color(move || {
                                if is_resolved {
                                    theme().muted_foreground
                                } else {
                                    theme().foreground
                                }
                            }),
                    )
                    // Threaded replies
                    .child(when(
                        move || has_replies,
                        move || {
                            let list = replies.clone();
                            view()
                                .flex_col()
                                .gap_1()
                                .pl(px(8.0))
                                .border_l(px(2.0))
                                .border_color(move || theme().border)
                                .children(list.into_iter().map(|r| {
                                    view()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .child(
                                            text(r.author)
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || theme().muted_foreground),
                                        )
                                        .child(
                                            text(r.body)
                                                .text_xs()
                                                .text_color(move || theme().foreground),
                                        )
                                }))
                        },
                    ))
                    // Action buttons
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .pt_1()
                            .child(action_button(
                                "Reply",
                                ButtonVariant::Ghost,
                                move || {
                                    on_studio_action(TypstStudioAction::ReplyToComment(
                                        id_for_reply.clone(),
                                    ));
                                },
                            ))
                            .child(action_button(
                                resolve_label,
                                ButtonVariant::Secondary,
                                move || {
                                    on_studio_action(TypstStudioAction::ToggleResolveComment {
                                        id: id_for_resolve.clone(),
                                        resolved: next_resolved,
                                    });
                                },
                            ))
                            .child(action_button(
                                "Delete",
                                ButtonVariant::Ghost,
                                move || {
                                    on_studio_action(TypstStudioAction::DeleteComment(
                                        id_for_delete.clone(),
                                    ));
                                },
                            )),
                    )
            },
        )))
        // Snapshot History Section
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(move || theme().border)
                .child(section_label("SNAPSHOT HISTORY"))
                .child(view().flex_1())
                .child(pill_badge(move || {
                    format!("{} saved", cx.snapshots.with(Vec::len))
                })),
        )
        .child(action_button(
            "Save Snapshot",
            ButtonVariant::Primary,
            move || on_studio_action(TypstStudioAction::SaveSnapshot),
        ))
        .child(when(
            move || snapshot_rows.with(Vec::is_empty),
            move || {
                view()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text("No snapshots recorded yet. Click Save Snapshot to store a local restore point.")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(view().flex_col().gap_1().child(each(
            move || snapshot_rows.get(),
            |(id, _, _, _, added, removed)| (*id, *added, *removed),
            move |snap_sig, _idx| {
                let (snap_id, label, ts, line_count, added, removed) = snap_sig.get_untracked();
                let time_label = format_relative_timestamp(ts);
                let diff_label = if added == 0 && removed == 0 {
                    "Identical".to_owned()
                } else {
                    format!("+{added} / -{removed}")
                };

                view()
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(label)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground)
                                    .min_w(px(0.0))
                                    .flex_1(),
                            )
                            .child(
                                text(time_label)
                                    .text_size(px(10.0))
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(pill_badge(format!("{line_count} lines")))
                            .child(pill_badge(diff_label))
                            .child(view().flex_1())
                            .child(action_button(
                                "Restore",
                                ButtonVariant::Secondary,
                                move || {
                                    on_studio_action(TypstStudioAction::RestoreSnapshot(snap_id));
                                },
                            )),
                    )
            },
        )))
}

/// Formats a Unix seconds timestamp into a concise human-readable relative label.
fn format_relative_timestamp(timestamp_unix_s: u64) -> String {
    if timestamp_unix_s == 0 {
        return "Saved".to_owned();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let delta = now.saturating_sub(timestamp_unix_s);
    if delta < 60 {
        "Just now".to_owned()
    } else if delta < 3_600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3_600)
    } else {
        format!("{}d ago", delta / 86_400)
    }
}

fn section_label(label: &'static str) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
}

fn kv_row(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(value)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}

fn metric_tile(label: &'static str, value: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .min_w(px(74.0))
        .flex_1()
        .p_2()
        .rounded(px(6.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .items_start()
        .child(
            text(value)
                .number_of_lines(1)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(
            text(label)
                .number_of_lines(1)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

fn compact_icon_action(
    icon: Icon,
    label: &'static str,
    a11y_label: &'static str,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .tooltip(bar_tooltip(a11y_label))
        .selected(selected)
        .cursor(Cursor::Pointer)
        .h(px(28.0))
        .px(px(7.0))
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .rounded(move || theme().radius * 0.6)
        .border_curve(BorderCurve::Continuous)
        .bg(move || theme().secondary)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .selected_style(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon_view(icon, 16.0))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().secondary_foreground),
        )
}

/// Cleanly truncates a Typst identifier or text excerpt to `max_chars` characters.
fn truncate_label(raw: &str, max_chars: usize) -> String {
    let count = raw.chars().count();
    if count <= max_chars {
        return raw.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = raw.chars().take(keep).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combining_marks_are_centered_with_dotted_circle_base() {
        assert_eq!(display_symbol_glyph("\u{0302}"), "\u{25CC}\u{0302}");
        assert_eq!(display_symbol_glyph("\u{20D7}"), "\u{25CC}\u{20D7}");
        assert_eq!(display_symbol_glyph("α"), "α");
        assert_eq!(display_symbol_glyph("∑"), "∑");
    }

    #[test]
    fn compact_symbol_tile_labels_are_unique_and_concise_for_all_official_symbols() {
        let catalog = typst_symbol_catalog();
        assert!(
            catalog.len() >= 1000,
            "expected >= 1000 official Typst 0.15.1 symbols, got {}",
            catalog.len()
        );
        assert!(
            catalog.len() <= MAX_SYMBOL_TILES,
            "MAX_SYMBOL_TILES ({MAX_SYMBOL_TILES}) must fit full catalog ({})",
            catalog.len()
        );
        assert!(
            symbol_search_placeholder().contains(&catalog.len().to_string()),
            "dynamic search placeholder `{}` must include total catalog count",
            symbol_search_placeholder()
        );
        let mut seen = HashSet::with_capacity(catalog.len());
        for entry in catalog {
            let label = compact_symbol_tile_label(entry.typst_name);
            if entry.typst_name.len() <= 10 {
                assert_eq!(label, entry.typst_name);
            }
            assert!(
                label.chars().count() <= 16,
                "compact label `{label}` for `{}` exceeds 16-char tile budget",
                entry.typst_name
            );
            assert!(
                seen.insert(label.clone()),
                "duplicate compact symbol tile label `{label}` for `{}`",
                entry.typst_name
            );

            let tip = format_symbol_tooltip(entry.typst_name, entry.description, entry.unicode);
            assert!(
                tip.contains(" | ") && tip.contains("U+"),
                "unexpected tooltip format `{tip}`"
            );
            assert!(
                !tip.contains('\u{00B7}') && !tip.contains('\u{2014}'),
                "tooltip `{tip}` must not contain centered dots or em dashes"
            );
        }
    }

    #[test]
    fn active_heading_tracks_enclosing_cursor_line() {
        let headings = vec![
            OutlineHeading {
                level: 1,
                title: "Intro".to_owned(),
                line: 2,
                byte_offset: 0,
            },
            OutlineHeading {
                level: 2,
                title: "Methods".to_owned(),
                line: 10,
                byte_offset: 40,
            },
            OutlineHeading {
                level: 2,
                title: "Results".to_owned(),
                line: 25,
                byte_offset: 120,
            },
        ];
        assert_eq!(find_active_heading_index(&headings, 1), None);
        assert_eq!(find_active_heading_index(&headings, 2), Some(0));
        assert_eq!(find_active_heading_index(&headings, 9), Some(0));
        assert_eq!(find_active_heading_index(&headings, 10), Some(1));
        assert_eq!(find_active_heading_index(&headings, 42), Some(2));
    }

    #[test]
    fn diagnostic_line_and_col_parser_extracts_locations() {
        assert_eq!(
            parse_diagnostic_line_col("[Error] L12:5 unknown variable `x`"),
            Some((12, 5))
        );
        assert_eq!(
            parse_diagnostic_line_col("[Warning] L4 unused"),
            Some((4, 1))
        );
        assert_eq!(parse_diagnostic_line_col("Compilation failed"), None);
    }

    #[test]
    fn export_actions_cover_all_thirteen_formats() {
        assert_eq!(TypstExportAction::ALL.len(), 13);
        let opts = ExportOptions {
            ppi: Some(300),
            merged: true,
            ..ExportOptions::default()
        };
        assert_eq!(
            TypstExportAction::Png.to_export_format(144, &opts),
            ExportFormat::Png {
                ppi: 300,
                merged: true
            }
        );
        assert_eq!(
            TypstExportAction::Bundle.to_export_format(144, &opts),
            ExportFormat::Bundle
        );
        assert_eq!(
            TypstExportAction::Docx.to_export_format(144, &opts),
            ExportFormat::Docx
        );
        assert_eq!(
            TypstExportAction::Tex.to_export_format(144, &opts),
            ExportFormat::Tex
        );
        assert_eq!(
            TypstExportAction::Pdfpc.to_export_format(144, &opts),
            ExportFormat::Pdfpc
        );
    }

    #[test]
    fn symbol_tile_geometry_scales_smoothly_for_option_a_option_b_and_fill_pct() {
        let opt_a = compute_symbol_tile_geometry(64, true, 92);
        assert_eq!(opt_a.tile_w, 64.0);
        assert!(opt_a.tile_h >= 64.0);
        assert!(opt_a.svg_w > 50.0 && opt_a.svg_w < opt_a.tile_w);
        assert!(opt_a.svg_h > 40.0 && opt_a.svg_h < opt_a.tile_h);
        assert!(opt_a.label_font_px >= 9.0 && opt_a.label_font_px <= 10.0);

        let opt_b = compute_symbol_tile_geometry(64, false, 92);
        assert_eq!(opt_b.tile_w, 64.0);
        assert_eq!(opt_b.tile_h, 64.0);
        assert!((opt_b.svg_w - opt_b.svg_h).abs() < 0.01);
        // At 92% fill on a 64px square box (60px inner stage), glyph reaches ~55.2px.
        assert!(opt_b.svg_w > opt_a.svg_h);
        assert!((opt_b.svg_w - 55.2).abs() < 0.2);

        // Changing fill percentage scales the SVG proportionally without changing tile box size.
        let fill_80 = compute_symbol_tile_geometry(64, false, 80);
        let fill_100 = compute_symbol_tile_geometry(64, false, 100);
        assert_eq!(fill_80.tile_w, 64.0);
        assert_eq!(fill_100.tile_w, 64.0);
        assert!(fill_80.svg_w < opt_b.svg_w && opt_b.svg_w < fill_100.svg_w);
        assert!(fill_100.svg_w <= 60.0);

        // Min/max clamping guards extreme inputs.
        let min_g = compute_symbol_tile_geometry(10, true, 10);
        assert_eq!(min_g.tile_w, f32::from(TYPST_SYMBOL_BOX_SIZE_MIN));
        let max_g = compute_symbol_tile_geometry(400, false, 200);
        assert_eq!(max_g.tile_w, f32::from(TYPST_SYMBOL_BOX_SIZE_MAX));
        assert_eq!(max_g.tile_h, f32::from(TYPST_SYMBOL_BOX_SIZE_MAX));

        // Category section test IDs cover all 26 official Tinymist symbol categories cleanly.
        assert_eq!(
            symbol_category_section_test_id("Greek"),
            "symbol-section-greek"
        );
        assert_eq!(
            symbol_category_section_test_id("Set Theory"),
            "symbol-section-set-theory"
        );
        assert_eq!(
            symbol_category_section_test_id("Function & Category"),
            "symbol-section-function-category"
        );
        assert_eq!(
            symbol_category_section_test_id("Double Struck"),
            "symbol-section-double-struck"
        );
        assert_eq!(
            symbol_category_section_test_id("Delimiters"),
            "symbol-section-delimiters"
        );
        assert_eq!(
            symbol_category_section_test_id("Accents"),
            "symbol-section-accents"
        );
        let section_ids: HashSet<String> = SYMBOL_CATEGORIES
            .iter()
            .map(|cat| symbol_category_section_test_id(cat))
            .collect();
        assert_eq!(section_ids.len(), SYMBOL_CATEGORIES.len());
    }
}
