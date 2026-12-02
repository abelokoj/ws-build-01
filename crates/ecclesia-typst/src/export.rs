//! Typst/Tinymist export formats, full 32-command Tinymist catalog, and CLI argument builder.

use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::TinymistConfig;

/// Errors raised when validating an [`ExportFormat`] or constructing compiler arguments.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ExportError {
    /// PNG rasterization requested an invalid PPI (0 or absurdly high).
    #[error("invalid PNG PPI `{0}`: must be between 1 and 2400")]
    InvalidPngPpi(u32),
    /// `typst query` requires a non-empty selector expression.
    #[error("query export requires a non-empty selector")]
    EmptyQuerySelector,
    /// `typst_extra_args` contained a conflicting `--pdf-standard` override.
    #[error("conflicting `--pdf-standard` in typstExtraArgs while exporting {requested:?}")]
    ConflictingPdfStandard {
        /// Requested standard from [`ExportFormat::Pdf`].
        requested: PdfStandard,
    },
    /// PDF/UA-1 or PDF/A requires paged export mode rather than HTML-only target flags.
    #[error(
        "PDF standard `{standard:?}` cannot be combined with `--features html` in typstExtraArgs"
    )]
    IncompatiblePdfFeatureFlag {
        /// Requested PDF archival/accessibility standard.
        standard: PdfStandard,
    },
}

/// Supported PDF output standards (including archival PDF/A and accessible PDF/UA-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PdfStandard {
    /// Standard PDF 1.7.
    #[default]
    Pdf17,
    /// Archival PDF/A-2b.
    PdfA2b,
    /// Archival PDF/A-3b (allows embedded attachments such as BibTeX/data).
    PdfA3b,
    /// Accessible PDF/UA-1 (Universal Accessibility).
    PdfUa1,
}

impl PdfStandard {
    /// Returns the exact `--pdf-standard` flag value accepted by `typst` / `tinymist`.
    #[must_use]
    pub const fn as_cli_flag(&self) -> &'static str {
        match self {
            Self::Pdf17 => "1.7",
            Self::PdfA2b => "a-2b",
            Self::PdfA3b => "a-3b",
            Self::PdfUa1 => "ua-1",
        }
    }
}

/// Serialization format for `typst query` / `tinymist.exportQuery`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueryFormat {
    /// JSON array output.
    #[default]
    Json,
    /// YAML document output.
    Yaml,
}

impl QueryFormat {
    /// Returns the CLI flag string (`"json"` or `"yaml"`).
    #[must_use]
    pub const fn as_cli_flag(&self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Yaml => "yaml",
        }
    }
}

/// Every export target supported by Ecclesia Editor's Typst/Tinymist pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportFormat {
    /// Export PDF conforming to a specific [`PdfStandard`].
    Pdf(PdfStandard),
    /// Export raster PNG images (per-page or merged into one tall strip).
    Png {
        /// Pixels per inch (e.g. `144`, `300`).
        ppi: u32,
        /// Merge all pages vertically into a single PNG image.
        merged: bool,
    },
    /// Export vector SVG graphics (per-page or merged into one tall SVG).
    Svg {
        /// Merge all pages vertically into a single SVG image.
        merged: bool,
    },
    /// Export HTML document.
    Html,
    /// Export multi-artifact bundle (Typst 0.15 / Tinymist).
    Bundle,
    /// Export Microsoft Word `.docx` document via Tinymist.
    Docx,
    /// Export presenter-console `.pdfpc` notes metadata via Tinymist.
    Pdfpc,
    /// Export Markdown via Tinymist.
    Markdown,
    /// Export LaTeX (`.tex`) via Tinymist.
    Tex,
    /// Export plain text via Tinymist.
    PlainText,
    /// Export ANSI syntax-highlighted text via Tinymist.
    AnsiHighlight,
    /// Execute a Typst query selector and serialize matches.
    Query {
        /// Typst query selector (e.g. `"heading"`, `"<sec:intro>"`).
        selector: String,
        /// Output serialization format.
        format: QueryFormat,
    },
}

impl ExportFormat {
    /// Default file extension (without leading `.`) for this export format.
    #[must_use]
    pub const fn default_extension(&self) -> &'static str {
        match self {
            Self::Pdf(_) => "pdf",
            Self::Png { .. } => "png",
            Self::Svg { .. } => "svg",
            Self::Html => "html",
            Self::Bundle => "bundle",
            Self::Docx => "docx",
            Self::Pdfpc => "pdfpc",
            Self::Markdown => "md",
            Self::Tex => "tex",
            Self::PlainText => "txt",
            Self::AnsiHighlight => "ansi",
            Self::Query {
                format: QueryFormat::Json,
                ..
            } => "json",
            Self::Query {
                format: QueryFormat::Yaml,
                ..
            } => "yaml",
        }
    }

    /// Returns whether this export format relies on Tinymist-specific export pipelines
    /// rather than stock `typst compile`.
    #[must_use]
    pub const fn requires_tinymist_cli(&self) -> bool {
        matches!(
            self,
            Self::Png { merged: true, .. }
                | Self::Svg { merged: true }
                | Self::Bundle
                | Self::Docx
                | Self::Pdfpc
                | Self::Markdown
                | Self::Tex
                | Self::PlainText
                | Self::AnsiHighlight
        )
    }

    /// Validates format parameters before invoking a compiler backend.
    pub fn validate(&self) -> Result<(), ExportError> {
        match self {
            Self::Png { ppi, .. } if *ppi == 0 || *ppi > 2400 => {
                Err(ExportError::InvalidPngPpi(*ppi))
            }
            Self::Query { selector, .. } if selector.trim().is_empty() => {
                Err(ExportError::EmptyQuerySelector)
            }
            _ => Ok(()),
        }
    }
}

/// High-level grouping for commands in Ecclesia's command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandCategory {
    /// Live preview and slide presentation controls.
    Preview,
    /// Document and query export commands.
    Export,
    /// Multi-file project pinning and server lifecycle commands.
    Project,
    /// Universe templates and `@local` package authoring commands.
    TemplatesAndPackages,
    /// Symbol picker, font inspector, summary, and package documentation views.
    Inspection,
    /// Flamegraph profiling, metrics, and compilation tracing commands.
    DiagnosticsAndProfiling,
}

/// Complete catalog of all 32 Tinymist commands with 100% command-ID parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TinymistCommand {
    /// Start default side-by-side live preview (`tinymist.startDefaultPreview`).
    StartDefaultPreview,
    /// Start browsing preview that follows the active editor (`tinymist.browsingPreview`).
    BrowsingPreview,
    /// Launch preview in slide presentation mode (`tinymist.previewSlideMode`).
    PreviewSlideMode,
    /// Scroll preview to the current editor cursor location (`tinymist.scrollPreview`).
    ScrollPreview,
    /// Export the current document as PDF (`tinymist.exportCurrentPdf`).
    ExportCurrentPdf,
    /// Export the current document as SVG (`tinymist.exportSvg`).
    ExportSvg,
    /// Export the current document as PNG (`tinymist.exportPng`).
    ExportPng,
    /// Export the current document as HTML (`tinymist.exportHtml`).
    ExportHtml,
    /// Export the current document as Markdown (`tinymist.exportMarkdown`).
    ExportMarkdown,
    /// Export the current document as LaTeX (`tinymist.exportTeX`).
    ExportTeX,
    /// Export the current document as plain text (`tinymist.exportText`).
    ExportText,
    /// Export the current document with ANSI highlighting (`tinymist.exportAnsiHighlight`).
    ExportAnsiHighlight,
    /// Run a Typst query and export results (`tinymist.exportQuery`).
    ExportQuery,
    /// Open the interactive export configuration panel (`tinymist.showExportTool`).
    ShowExportTool,
    /// Pin the active document as the project's main entry (`tinymist.pinMain`).
    PinMain,
    /// Unpin the pinned main document (`tinymist.unpinMain`).
    UnpinMain,
    /// Focus the currently pinned main document tab (`tinymist.focusMain`).
    FocusMain,
    /// Clear Typst/Tinymist compilation and package caches (`tinymist.clearCache`).
    ClearCache,
    /// Restart the Typst/Tinymist compiler service (`tinymist.restartServer`).
    RestartServer,
    /// Open the Typst Universe template gallery (`tinymist.showTemplateGallery`).
    ShowTemplateGallery,
    /// Initialize a new project from a template in a new folder (`tinymist.initTemplate`).
    InitTemplate,
    /// Initialize a template directly inside the current folder (`tinymist.initTemplateInPlace`).
    InitTemplateInPlace,
    /// Open the Typst symbol picker & Detypify handwriting pad (`tinymist.showSymbolView`).
    ShowSymbolView,
    /// Open the discovered fonts inspector (`tinymist.showFontView`).
    ShowFontView,
    /// Open the document structure & word-count summary view (`tinymist.showSummary`).
    ShowSummary,
    /// Render and display documentation for a Typst package (`tinymist.showPackageDocs`).
    ShowPackageDocs,
    /// Scaffold a new `@local` Typst package (`tinymist.createLocalPackage`).
    CreateLocalPackage,
    /// Open an existing `@local` Typst package directory (`tinymist.openLocalPackage`).
    OpenLocalPackage,
    /// Profile compilation of the current file into a Speedscope flamegraph (`tinymist.profileCurrentFile`).
    ProfileCurrentFile,
    /// Profile the language server itself (`tinymist.profileServer`).
    ProfileServer,
    /// Fetch document metrics (words, chars, pages, labels) (`tinymist.getDocumentMetrics`).
    GetDocumentMetrics,
    /// Capture a detailed compilation trace (`tinymist.getDocumentTrace`).
    GetDocumentTrace,
}

impl TinymistCommand {
    /// Exhaustive list of all 32 Tinymist commands.
    pub const ALL: [Self; 32] = [
        Self::StartDefaultPreview,
        Self::BrowsingPreview,
        Self::PreviewSlideMode,
        Self::ScrollPreview,
        Self::ExportCurrentPdf,
        Self::ExportSvg,
        Self::ExportPng,
        Self::ExportHtml,
        Self::ExportMarkdown,
        Self::ExportTeX,
        Self::ExportText,
        Self::ExportAnsiHighlight,
        Self::ExportQuery,
        Self::ShowExportTool,
        Self::PinMain,
        Self::UnpinMain,
        Self::FocusMain,
        Self::ClearCache,
        Self::RestartServer,
        Self::ShowTemplateGallery,
        Self::InitTemplate,
        Self::InitTemplateInPlace,
        Self::ShowSymbolView,
        Self::ShowFontView,
        Self::ShowSummary,
        Self::ShowPackageDocs,
        Self::CreateLocalPackage,
        Self::OpenLocalPackage,
        Self::ProfileCurrentFile,
        Self::ProfileServer,
        Self::GetDocumentMetrics,
        Self::GetDocumentTrace,
    ];

    /// Canonical Tinymist command identifier (e.g. `"tinymist.exportCurrentPdf"`).
    #[must_use]
    pub const fn command_id(&self) -> &'static str {
        match self {
            Self::StartDefaultPreview => "tinymist.startDefaultPreview",
            Self::BrowsingPreview => "tinymist.browsingPreview",
            Self::PreviewSlideMode => "tinymist.previewSlideMode",
            Self::ScrollPreview => "tinymist.scrollPreview",
            Self::ExportCurrentPdf => "tinymist.exportCurrentPdf",
            Self::ExportSvg => "tinymist.exportSvg",
            Self::ExportPng => "tinymist.exportPng",
            Self::ExportHtml => "tinymist.exportHtml",
            Self::ExportMarkdown => "tinymist.exportMarkdown",
            Self::ExportTeX => "tinymist.exportTeX",
            Self::ExportText => "tinymist.exportText",
            Self::ExportAnsiHighlight => "tinymist.exportAnsiHighlight",
            Self::ExportQuery => "tinymist.exportQuery",
            Self::ShowExportTool => "tinymist.showExportTool",
            Self::PinMain => "tinymist.pinMain",
            Self::UnpinMain => "tinymist.unpinMain",
            Self::FocusMain => "tinymist.focusMain",
            Self::ClearCache => "tinymist.clearCache",
            Self::RestartServer => "tinymist.restartServer",
            Self::ShowTemplateGallery => "tinymist.showTemplateGallery",
            Self::InitTemplate => "tinymist.initTemplate",
            Self::InitTemplateInPlace => "tinymist.initTemplateInPlace",
            Self::ShowSymbolView => "tinymist.showSymbolView",
            Self::ShowFontView => "tinymist.showFontView",
            Self::ShowSummary => "tinymist.showSummary",
            Self::ShowPackageDocs => "tinymist.showPackageDocs",
            Self::CreateLocalPackage => "tinymist.createLocalPackage",
            Self::OpenLocalPackage => "tinymist.openLocalPackage",
            Self::ProfileCurrentFile => "tinymist.profileCurrentFile",
            Self::ProfileServer => "tinymist.profileServer",
            Self::GetDocumentMetrics => "tinymist.getDocumentMetrics",
            Self::GetDocumentTrace => "tinymist.getDocumentTrace",
        }
    }

    /// Human-readable command palette title.
    #[must_use]
    pub const fn title(&self) -> &'static str {
        match self {
            Self::StartDefaultPreview => "Typst: Preview Current File",
            Self::BrowsingPreview => "Typst: Browsing Preview",
            Self::PreviewSlideMode => "Typst: Preview in Slide Mode",
            Self::ScrollPreview => "Typst: Scroll Preview to Cursor",
            Self::ExportCurrentPdf => "Typst: Export Current File to PDF",
            Self::ExportSvg => "Typst: Export Current File to SVG",
            Self::ExportPng => "Typst: Export Current File to PNG",
            Self::ExportHtml => "Typst: Export Current File to HTML",
            Self::ExportMarkdown => "Typst: Export Current File to Markdown",
            Self::ExportTeX => "Typst: Export Current File to TeX",
            Self::ExportText => "Typst: Export Current File to Plain Text",
            Self::ExportAnsiHighlight => "Typst: Export ANSI Highlighted Text",
            Self::ExportQuery => "Typst: Export Query Results",
            Self::ShowExportTool => "Typst: Show Export Tool",
            Self::PinMain => "Typst: Pin Main File",
            Self::UnpinMain => "Typst: Unpin Main File",
            Self::FocusMain => "Typst: Focus Main File",
            Self::ClearCache => "Typst: Clear Cache",
            Self::RestartServer => "Typst: Restart Compiler Server",
            Self::ShowTemplateGallery => "Typst: Show Template Gallery",
            Self::InitTemplate => "Typst: Initialize Template",
            Self::InitTemplateInPlace => "Typst: Initialize Template In Place",
            Self::ShowSymbolView => "Typst: Show Symbol Picker",
            Self::ShowFontView => "Typst: Show Font Inspector",
            Self::ShowSummary => "Typst: Show Document Summary",
            Self::ShowPackageDocs => "Typst: Show Package Documentation",
            Self::CreateLocalPackage => "Typst: Create Local Package",
            Self::OpenLocalPackage => "Typst: Open Local Package",
            Self::ProfileCurrentFile => "Typst: Profile Current File",
            Self::ProfileServer => "Typst: Profile Compiler Server",
            Self::GetDocumentMetrics => "Typst: Get Document Metrics",
            Self::GetDocumentTrace => "Typst: Get Document Trace",
        }
    }

    /// Logical palette category for this command.
    #[must_use]
    pub const fn category(&self) -> CommandCategory {
        match self {
            Self::StartDefaultPreview
            | Self::BrowsingPreview
            | Self::PreviewSlideMode
            | Self::ScrollPreview => CommandCategory::Preview,
            Self::ExportCurrentPdf
            | Self::ExportSvg
            | Self::ExportPng
            | Self::ExportHtml
            | Self::ExportMarkdown
            | Self::ExportTeX
            | Self::ExportText
            | Self::ExportAnsiHighlight
            | Self::ExportQuery
            | Self::ShowExportTool => CommandCategory::Export,
            Self::PinMain
            | Self::UnpinMain
            | Self::FocusMain
            | Self::ClearCache
            | Self::RestartServer => CommandCategory::Project,
            Self::ShowTemplateGallery
            | Self::InitTemplate
            | Self::InitTemplateInPlace
            | Self::CreateLocalPackage
            | Self::OpenLocalPackage => CommandCategory::TemplatesAndPackages,
            Self::ShowSymbolView
            | Self::ShowFontView
            | Self::ShowSummary
            | Self::ShowPackageDocs => CommandCategory::Inspection,
            Self::ProfileCurrentFile
            | Self::ProfileServer
            | Self::GetDocumentMetrics
            | Self::GetDocumentTrace => CommandCategory::DiagnosticsAndProfiling,
        }
    }

    /// Looks up a [`TinymistCommand`] by its canonical `"tinymist.*"` identifier.
    #[must_use]
    pub fn from_command_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cmd| cmd.command_id() == id)
    }
}

/// Which external CLI driver should execute a [`CompileInvocation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompilerDriverKind {
    /// Standard `typst` CLI executable.
    TypstCli,
    /// `tinymist` CLI executable (required for merged SVG/PNG, Markdown, TeX, ANSI, and bundles).
    TinymistCli,
}

/// Fine-grained per-export CLI overrides passed to [`build_compile_args_with_options`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExportOptions {
    /// Optional page range selector forwarded to `--pages` (e.g. `"1-3,5"`).
    pub pages: Option<String>,
    /// Optional rasterization resolution override forwarded to `--ppi` (1..=2400).
    pub ppi: Option<u32>,
    /// Request transparent page background for PNG/SVG exports (`--fill transparent`).
    pub transparent_bg: bool,
    /// Merge all pages vertically into a single PNG or SVG artifact (`--merged`).
    pub merged: bool,
    /// Vertical spacing between pages in merged PNG/SVG exports (`--merged-gap <len>`).
    pub merged_gap: Option<String>,
    /// Explicit PDF accessibility tagging toggle (`Some(false)` emits `--no-pdf-tags`).
    pub pdf_tags: Option<bool>,
}

/// Prepared CLI invocation generated by [`build_compile_args`] or [`build_compile_args_with_options`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileInvocation {
    /// Recommended CLI driver (`typst` or `tinymist`).
    pub driver: CompilerDriverKind,
    /// Complete ordered CLI argument list (excluding argv\[0\]).
    pub args: Vec<String>,
    /// Non-fatal advisory warnings (for example, PDF/UA-1 accessibility reminders).
    pub warnings: Vec<String>,
}

/// Generates validated `typst` / `tinymist` CLI arguments for compiling or querying `entry`.
///
/// Validates PNG PPI bounds, non-empty query selectors, and conflicting PDF/UA-1 or PDF/A flags
/// inside `config.typst_extra_args`.
pub fn build_compile_args(
    config: &TinymistConfig,
    entry: &Path,
    format: &ExportFormat,
    output_path: &Path,
) -> Result<CompileInvocation, ExportError> {
    build_compile_args_with_options(
        config,
        entry,
        format,
        output_path,
        &ExportOptions::default(),
    )
}

/// Generates validated `typst` / `tinymist` CLI arguments for compiling or querying `entry`
/// with fine-grained [`ExportOptions`] overrides (`--pages`, `--ppi`, `--merged`,
/// `--merged-gap`, `--fill transparent`, `--no-pdf-tags`).
pub fn build_compile_args_with_options(
    config: &TinymistConfig,
    entry: &Path,
    format: &ExportFormat,
    output_path: &Path,
    options: &ExportOptions,
) -> Result<CompileInvocation, ExportError> {
    format.validate()?;
    if let Some(ppi) = options.ppi
        && (ppi == 0 || ppi > 2400)
    {
        return Err(ExportError::InvalidPngPpi(ppi));
    }

    let mut warnings = Vec::new();
    let driver = if config.server_path.is_some()
        || format.requires_tinymist_cli()
        || options.merged
        || options.merged_gap.is_some()
        || options.transparent_bg
    {
        CompilerDriverKind::TinymistCli
    } else {
        CompilerDriverKind::TypstCli
    };

    if let ExportFormat::Pdf(std) = format {
        validate_pdf_extra_args(&config.typst_extra_args, *std)?;
        if *std == PdfStandard::PdfUa1 {
            warnings.push(
                "PDF/UA-1 requires document metadata (title/language) and alt text on figures"
                    .to_owned(),
            );
        }
    }

    let mut args = Vec::new();

    match format {
        ExportFormat::Query {
            selector,
            format: qfmt,
        } => {
            args.push("query".to_owned());
            push_common_flags(config, &mut args);
            args.push("--format".to_owned());
            args.push(qfmt.as_cli_flag().to_owned());
            args.extend(config.typst_extra_args.iter().cloned());
            args.push(entry.to_string_lossy().into_owned());
            args.push(selector.clone());
        }
        _ => {
            args.push("compile".to_owned());
            push_common_flags(config, &mut args);
            match format {
                ExportFormat::Pdf(std) => {
                    args.push("--format".to_owned());
                    args.push("pdf".to_owned());
                    args.push("--pdf-standard".to_owned());
                    args.push(std.as_cli_flag().to_owned());
                    if options.pdf_tags == Some(false) {
                        args.push("--no-pdf-tags".to_owned());
                    }
                    if let Some(ppi) = options.ppi {
                        args.push("--ppi".to_owned());
                        args.push(ppi.to_string());
                    }
                }
                ExportFormat::Png { ppi, merged } => {
                    let effective_ppi = options.ppi.unwrap_or(*ppi);
                    let effective_merged = *merged || options.merged;
                    args.push("--format".to_owned());
                    args.push("png".to_owned());
                    args.push("--ppi".to_owned());
                    args.push(effective_ppi.to_string());
                    if effective_merged {
                        args.push("--merged".to_owned());
                        if let Some(gap) = options
                            .merged_gap
                            .as_deref()
                            .map(str::trim)
                            .filter(|g| !g.is_empty())
                        {
                            args.push("--merged-gap".to_owned());
                            args.push(gap.to_owned());
                        }
                    }
                    if options.transparent_bg {
                        args.push("--fill".to_owned());
                        args.push("transparent".to_owned());
                    }
                }
                ExportFormat::Svg { merged } => {
                    let effective_merged = *merged || options.merged;
                    args.push("--format".to_owned());
                    args.push("svg".to_owned());
                    if effective_merged {
                        args.push("--merged".to_owned());
                        if let Some(gap) = options
                            .merged_gap
                            .as_deref()
                            .map(str::trim)
                            .filter(|g| !g.is_empty())
                        {
                            args.push("--merged-gap".to_owned());
                            args.push(gap.to_owned());
                        }
                    }
                    if options.transparent_bg {
                        args.push("--fill".to_owned());
                        args.push("transparent".to_owned());
                    }
                }
                ExportFormat::Html => {
                    args.push("--format".to_owned());
                    args.push("html".to_owned());
                    if !extra_args_has_html_feature(&config.typst_extra_args) {
                        args.push("--features".to_owned());
                        args.push("html".to_owned());
                    }
                }
                ExportFormat::Bundle => {
                    args.push("--format".to_owned());
                    args.push("bundle".to_owned());
                }
                ExportFormat::Docx => {
                    args.push("--format".to_owned());
                    args.push("docx".to_owned());
                }
                ExportFormat::Pdfpc => {
                    args.push("--format".to_owned());
                    args.push("pdfpc".to_owned());
                }
                ExportFormat::Markdown => {
                    args.push("--format".to_owned());
                    args.push("markdown".to_owned());
                }
                ExportFormat::Tex => {
                    args.push("--format".to_owned());
                    args.push("tex".to_owned());
                }
                ExportFormat::PlainText => {
                    args.push("--format".to_owned());
                    args.push("text".to_owned());
                }
                ExportFormat::AnsiHighlight => {
                    args.push("--format".to_owned());
                    args.push("ansi-highlight".to_owned());
                }
                ExportFormat::Query { .. } => {}
            }
            if let Some(pages) = options
                .pages
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
            {
                args.push("--pages".to_owned());
                args.push(pages.to_owned());
            }
            append_deduped_extra_args(&mut args, &config.typst_extra_args, format);
            args.push(entry.to_string_lossy().into_owned());
            args.push(output_path.to_string_lossy().into_owned());
        }
    }

    Ok(CompileInvocation {
        driver,
        args,
        warnings,
    })
}

fn push_common_flags(config: &TinymistConfig, args: &mut Vec<String>) {
    if let Some(root) = &config.root_path {
        args.push("--root".to_owned());
        args.push(root.to_string_lossy().into_owned());
    }
    for font_dir in &config.font_paths {
        args.push("--font-path".to_owned());
        args.push(font_dir.to_string_lossy().into_owned());
    }
    if !config.system_fonts {
        args.push("--ignore-system-fonts".to_owned());
    }
}

fn extra_args_has_html_feature(extra: &[String]) -> bool {
    let mut iter = extra.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--features" {
            if iter
                .peek()
                .is_some_and(|next| next.split(',').any(|feat| feat.trim() == "html"))
            {
                return true;
            }
        } else if let Some(feats) = arg.strip_prefix("--features=")
            && feats.split(',').any(|feat| feat.trim() == "html")
        {
            return true;
        }
    }
    false
}

fn append_deduped_extra_args(args: &mut Vec<String>, extra: &[String], format: &ExportFormat) {
    let pdf_flag = match format {
        ExportFormat::Pdf(std) => Some(std.as_cli_flag()),
        _ => None,
    };
    let is_html = matches!(format, ExportFormat::Html);
    let mut html_feature_seen = false;

    let mut i = 0usize;
    while i < extra.len() {
        let arg = &extra[i];
        if let Some(expected_std) = pdf_flag {
            if arg == "--pdf-standard" {
                if extra.get(i + 1).map(String::as_str) == Some(expected_std) {
                    i += 2;
                    continue;
                }
            } else if let Some(val) = arg.strip_prefix("--pdf-standard=")
                && val == expected_std
            {
                i += 1;
                continue;
            }
        }

        if is_html {
            if arg == "--features"
                && let Some(next) = extra.get(i + 1)
                && next.trim() == "html"
            {
                if html_feature_seen {
                    i += 2;
                    continue;
                }
                html_feature_seen = true;
                args.push(arg.clone());
                args.push(next.clone());
                i += 2;
                continue;
            } else if let Some(feats) = arg.strip_prefix("--features=")
                && feats.trim() == "html"
            {
                if html_feature_seen {
                    i += 1;
                    continue;
                }
                html_feature_seen = true;
                args.push(arg.clone());
                i += 1;
                continue;
            } else if (arg == "--features"
                && extra
                    .get(i + 1)
                    .is_some_and(|next| next.split(',').any(|f| f.trim() == "html")))
                || arg
                    .strip_prefix("--features=")
                    .is_some_and(|feats| feats.split(',').any(|f| f.trim() == "html"))
            {
                html_feature_seen = true;
            }
        }

        args.push(arg.clone());
        i += 1;
    }
}

fn validate_pdf_extra_args(extra: &[String], requested: PdfStandard) -> Result<(), ExportError> {
    let mut iter = extra.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--pdf-standard" {
            let next = iter.peek().map(|s| s.as_str());
            if next != Some(requested.as_cli_flag()) {
                return Err(ExportError::ConflictingPdfStandard { requested });
            }
        } else if let Some(val) = arg.strip_prefix("--pdf-standard=")
            && val != requested.as_cli_flag()
        {
            return Err(ExportError::ConflictingPdfStandard { requested });
        }

        if arg == "--features"
            && iter
                .peek()
                .is_some_and(|next| next.split(',').any(|feat| feat.trim() == "html"))
        {
            return Err(ExportError::IncompatiblePdfFeatureFlag {
                standard: requested,
            });
        } else if let Some(feats) = arg.strip_prefix("--features=")
            && feats.split(',').any(|feat| feat.trim() == "html")
        {
            return Err(ExportError::IncompatiblePdfFeatureFlag {
                standard: requested,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn command_catalog_has_32_unique_commands() {
        assert_eq!(TinymistCommand::ALL.len(), 32);
        let ids: HashSet<&str> = TinymistCommand::ALL
            .iter()
            .map(TinymistCommand::command_id)
            .collect();
        assert_eq!(ids.len(), 32);

        for cmd in TinymistCommand::ALL {
            assert_eq!(
                TinymistCommand::from_command_id(cmd.command_id()),
                Some(cmd)
            );
            assert!(!cmd.title().is_empty());
        }
    }

    #[test]
    fn builds_pdf_ua1_and_validates_conflicts() {
        let mut cfg = TinymistConfig {
            root_path: Some(PathBuf::from("/doc")),
            font_paths: vec![PathBuf::from("/doc/fonts")],
            system_fonts: false,
            ..Default::default()
        };

        let inv = build_compile_args(
            &cfg,
            Path::new("/doc/main.typ"),
            &ExportFormat::Pdf(PdfStandard::PdfUa1),
            Path::new("/doc/main.pdf"),
        )
        .unwrap();

        assert_eq!(inv.driver, CompilerDriverKind::TypstCli);
        assert!(inv.args.contains(&"--pdf-standard".to_owned()));
        assert!(inv.args.contains(&"ua-1".to_owned()));
        assert!(inv.args.contains(&"--ignore-system-fonts".to_owned()));
        assert!(!inv.warnings.is_empty());

        cfg.typst_extra_args = vec!["--pdf-standard=a-2b".to_owned()];
        let err = build_compile_args(
            &cfg,
            Path::new("/doc/main.typ"),
            &ExportFormat::Pdf(PdfStandard::PdfUa1),
            Path::new("/doc/main.pdf"),
        )
        .unwrap_err();
        assert_eq!(
            err,
            ExportError::ConflictingPdfStandard {
                requested: PdfStandard::PdfUa1
            }
        );
    }

    #[test]
    fn builds_query_and_merged_tinymist_args() {
        let cfg = TinymistConfig::default();

        let query_inv = build_compile_args(
            &cfg,
            Path::new("paper.typ"),
            &ExportFormat::Query {
                selector: "heading".to_owned(),
                format: QueryFormat::Yaml,
            },
            Path::new("headings.yaml"),
        )
        .unwrap();
        assert_eq!(query_inv.args[0], "query");
        assert!(query_inv.args.contains(&"yaml".to_owned()));
        assert_eq!(query_inv.args.last().map(String::as_str), Some("heading"));

        let merged_png = build_compile_args(
            &cfg,
            Path::new("slides.typ"),
            &ExportFormat::Png {
                ppi: 288,
                merged: true,
            },
            Path::new("slides.png"),
        )
        .unwrap();
        assert_eq!(merged_png.driver, CompilerDriverKind::TinymistCli);
        assert!(merged_png.args.contains(&"--merged".to_owned()));
        assert!(merged_png.args.contains(&"288".to_owned()));

        assert!(matches!(
            build_compile_args(
                &cfg,
                Path::new("a.typ"),
                &ExportFormat::Png {
                    ppi: 0,
                    merged: false
                },
                Path::new("a.png"),
            ),
            Err(ExportError::InvalidPngPpi(0))
        ));
    }

    #[test]
    fn deduplicates_matching_pdf_standard_and_html_feature_flags() {
        let pdf_cfg = TinymistConfig {
            typst_extra_args: vec![
                "--pdf-standard".to_owned(),
                "ua-1".to_owned(),
                "--pdf-standard=ua-1".to_owned(),
                "--input".to_owned(),
                "draft=true".to_owned(),
            ],
            ..Default::default()
        };
        let pdf_inv = build_compile_args(
            &pdf_cfg,
            Path::new("paper.typ"),
            &ExportFormat::Pdf(PdfStandard::PdfUa1),
            Path::new("paper.pdf"),
        )
        .unwrap();
        let pdf_std_count = pdf_inv
            .args
            .iter()
            .filter(|a| a.as_str() == "--pdf-standard" || a.starts_with("--pdf-standard="))
            .count();
        assert_eq!(pdf_std_count, 1);
        assert!(pdf_inv.args.contains(&"draft=true".to_owned()));

        let html_cfg = TinymistConfig {
            typst_extra_args: vec![
                "--features".to_owned(),
                "html".to_owned(),
                "--features=html".to_owned(),
            ],
            ..Default::default()
        };
        let html_inv = build_compile_args(
            &html_cfg,
            Path::new("site.typ"),
            &ExportFormat::Html,
            Path::new("site.html"),
        )
        .unwrap();
        let html_feat_count = html_inv
            .args
            .iter()
            .filter(|a| a.as_str() == "--features" || a.starts_with("--features="))
            .count();
        assert_eq!(html_feat_count, 1);
    }

    #[test]
    fn supports_bundle_docx_and_pdfpc_targets() {
        let cfg = TinymistConfig::default();

        assert_eq!(ExportFormat::Bundle.default_extension(), "bundle");
        assert!(ExportFormat::Bundle.requires_tinymist_cli());
        let bundle = build_compile_args(
            &cfg,
            Path::new("book.typ"),
            &ExportFormat::Bundle,
            Path::new("book.bundle"),
        )
        .unwrap();
        assert_eq!(bundle.driver, CompilerDriverKind::TinymistCli);
        assert!(bundle.args.contains(&"bundle".to_owned()));

        assert_eq!(ExportFormat::Docx.default_extension(), "docx");
        assert!(ExportFormat::Docx.requires_tinymist_cli());
        let docx = build_compile_args(
            &cfg,
            Path::new("report.typ"),
            &ExportFormat::Docx,
            Path::new("report.docx"),
        )
        .unwrap();
        assert_eq!(docx.driver, CompilerDriverKind::TinymistCli);
        assert!(docx.args.contains(&"docx".to_owned()));

        assert_eq!(ExportFormat::Pdfpc.default_extension(), "pdfpc");
        assert!(ExportFormat::Pdfpc.requires_tinymist_cli());
        let pdfpc = build_compile_args(
            &cfg,
            Path::new("slides.typ"),
            &ExportFormat::Pdfpc,
            Path::new("slides.pdfpc"),
        )
        .unwrap();
        assert_eq!(pdfpc.driver, CompilerDriverKind::TinymistCli);
        assert!(pdfpc.args.contains(&"pdfpc".to_owned()));
    }

    #[test]
    fn builds_compile_args_with_export_options() {
        let cfg = TinymistConfig::default();

        let pdf_opts = ExportOptions {
            pages: Some("1-3,5".to_owned()),
            ppi: Some(300),
            pdf_tags: Some(false),
            ..Default::default()
        };
        let pdf_inv = build_compile_args_with_options(
            &cfg,
            Path::new("paper.typ"),
            &ExportFormat::Pdf(PdfStandard::PdfA3b),
            Path::new("paper.pdf"),
            &pdf_opts,
        )
        .unwrap();
        assert_eq!(pdf_inv.driver, CompilerDriverKind::TypstCli);
        assert!(pdf_inv.args.windows(2).any(|w| w == ["--pages", "1-3,5"]));
        assert!(pdf_inv.args.windows(2).any(|w| w == ["--ppi", "300"]));
        assert!(
            pdf_inv
                .args
                .windows(2)
                .any(|w| w == ["--pdf-standard", "a-3b"])
        );
        assert!(pdf_inv.args.contains(&"--no-pdf-tags".to_owned()));

        let png_opts = ExportOptions {
            pages: Some("2-4".to_owned()),
            ppi: Some(216),
            transparent_bg: true,
            merged: true,
            merged_gap: Some("12pt".to_owned()),
            pdf_tags: None,
        };
        let png_inv = build_compile_args_with_options(
            &cfg,
            Path::new("deck.typ"),
            &ExportFormat::Png {
                ppi: 144,
                merged: false,
            },
            Path::new("deck.png"),
            &png_opts,
        )
        .unwrap();
        assert_eq!(png_inv.driver, CompilerDriverKind::TinymistCli);
        assert!(png_inv.args.windows(2).any(|w| w == ["--ppi", "216"]));
        assert!(png_inv.args.contains(&"--merged".to_owned()));
        assert!(
            png_inv
                .args
                .windows(2)
                .any(|w| w == ["--merged-gap", "12pt"])
        );
        assert!(
            png_inv
                .args
                .windows(2)
                .any(|w| w == ["--fill", "transparent"])
        );
        assert!(png_inv.args.windows(2).any(|w| w == ["--pages", "2-4"]));

        let bad_opts = ExportOptions {
            ppi: Some(0),
            ..Default::default()
        };
        assert_eq!(
            build_compile_args_with_options(
                &cfg,
                Path::new("paper.typ"),
                &ExportFormat::Pdf(PdfStandard::Pdf17),
                Path::new("paper.pdf"),
                &bad_opts,
            ),
            Err(ExportError::InvalidPngPpi(0))
        );
    }
}
