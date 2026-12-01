//! Native Typst & 100% Tinymist parity core engine for Ecclesia Editor.
//!
//! Provides:
//! - [`config`]: Complete `tinymist.*` configuration model, color-inversion policies, and
//!   JSONC-tolerant `.vscode/settings.json` importer.
//! - [`project`]: `SingleFile` (`pinMain`) & `LockDatabase` (`tinymist.lock`) project resolution
//!   plus `$root/$dir/$name` output path expansion.
//! - [`export`]: All 10 export formats (including PDF/UA-1 & PDF/A), all 32 Tinymist commands,
//!   and validated `typst` / `tinymist` CLI invocation builder.
//! - [`preview_sync`]: Per-page 2D R-Tree spatial index for bidirectional Preview <-> Source sync,
//!   native rendered text search, and preview layout modes.
//! - [`tools`]: 340-symbol categorized Typst catalog, pure-Rust offline Detypify stroke
//!   recognizer, smart drag-and-drop asset formatting, outline / `<label>` / BibTeX / Hayagriva
//!   indexers, Speedscope flamegraph exporter, and `@preview`/`@local` package spec resolver.
//! - [`backend`]: Clean [`TypstCompilerBackend`] trait boundary, [`SubprocessTypstBackend`]
//!   fallback driver, binary auto-detection, font discovery, live PNG preview compilation, and
//!   managed background `tinymist lsp` process runner integrated with [`ecclesia_net::NetGate`].
//! - [`dark_mode`]: Fast PNG header inspection and hue-preserving Smart Dark Mode inversion.
//! - [`watch`]: Persistent warm `typst watch` incremental preview session.
//! - [`lsp_client`]: Full bidirectional JSON-RPC 2.0 `tinymist lsp` client over stdio.
//! - [`completions`]: 120+ offline Typst command/function docs, autocomplete, and 12-template
//!   Tinymist / Typst Universe starter gallery.

#![forbid(unsafe_code)]

pub mod backend;
pub mod completions;
pub mod config;
pub mod dark_mode;
pub mod export;
pub mod lsp_client;
pub mod pdf_text;
pub mod preview_sync;
pub mod project;
pub mod synctex;
pub mod tools;
pub mod watch;

pub use backend::{
    BackendError, CompileOutput, CompiledPageMeta, DetectedTool, DiagnosticSeverity,
    DocumentMetrics, RenderedTypstPage, SubprocessTypstBackend, TinymistBackgroundProcess,
    ToolSource, TypstCompilerBackend, TypstDiagnostic, TypstPreviewResult,
    compile_typst_preview_pages, compute_typst_document_metrics, detect_tinymist_binary,
    detect_typst_binary, list_available_typst_fonts, normalize_user_binary_path,
    parse_cli_diagnostics,
};
pub use completions::{
    TypstDocEntry, TypstTemplateSpec, complete_typst_prefix, extract_identifier_at_end,
    lookup_typst_doc, typst_command_catalog, typst_template_gallery,
};
pub use config::{
    CompileStatusMode, ConfigError, CopyAndPasteMode, DragAndDropMode, ExportTarget, ExportTrigger,
    FormatterMode, HoverPeriscopeMode, InvertMode, LintWhen, PreviewInvertColors,
    PreviewScrollSync, ProjectResolutionMode, SemanticTokensMode, ShowExportFileIn,
    SymbolCompletionMode, SyntaxOnlyMode, ThemePolarity, TinymistConfig,
};
pub use dark_mode::{
    invert_png_for_dark_mode, invert_svg_for_dark_mode, read_png_dimensions, read_svg_dimensions_pt,
};
pub use export::{
    CommandCategory, CompileInvocation, CompilerDriverKind, ExportError, ExportFormat, PdfStandard,
    QueryFormat, TinymistCommand, build_compile_args,
};
pub use lsp_client::{
    LspCompletionItem, LspDiagnosticItem, LspHoverInfo, LspTextEdit, TinymistLspClient,
    apply_lsp_text_edits,
};
pub use pdf_text::{
    PageTextLayer, SelectionHighlightRect, TextRun, extract_typst_pdf_text_layers,
    parse_pdf_text_layers,
};
pub use preview_sync::{PageRect, PreviewLayoutMode, PreviewSpatialIndex, SourceSpan, SpatialItem};
pub use project::{
    LockDocumentEntry, ProjectError, ProjectResolutionState, ResolutionSource,
    ResolvedProjectEntry, TinymistLockDatabase, resolve_output_path, scan_typst_dependencies,
};
pub use synctex::{EditorJumpTarget, PreviewJumpTarget, TinymistSyncSession};
pub use tools::{
    BibEntry, InsertContext, OutlineHeading, PackageDownloadError, PackageNamespace, PackageSpec,
    PackageSpecError, PackageVersion, ProfileSample, SYMBOL_CATEGORIES, SymbolCategory,
    SymbolEntry, SymbolMatch, TypstLabelDef, TypstLabelIndex, TypstRefUsage, TypstSymbol,
    classify_handwritten_strokes, export_speedscope_json, extract_typst_labels,
    extract_typst_outline, format_dropped_asset, format_symbol_insert, parse_bibtex_entries,
    parse_hayagriva_entries, search_symbols, symbols_by_category, typst_symbol_catalog,
};
pub use watch::TypstWatchSession;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ecclesia_net::{NetGate, NetworkMode};

    use super::*;

    #[test]
    fn end_to_end_workspace_config_project_export_and_preview_sync() {
        let vscode_json = r#"{
            // Thesis Tinymist settings
            "tinymist.rootPath": "/thesis",
            "tinymist.projectResolution": "lockDatabase",
            "tinymist.outputPath": "$root/out/$dir/$name",
            "tinymist.preview.invertColors": {
                "rest": "auto",
                "image": "never"
            }
        }"#;
        let cfg = TinymistConfig::from_vscode_settings_json(vscode_json).unwrap();
        assert!(
            cfg.preview_invert_colors
                .should_invert("rest", ThemePolarity::Dark)
        );
        assert!(
            !cfg.preview_invert_colors
                .should_invert("image", ThemePolarity::Dark)
        );

        let lock = r#"
            [[document]]
            id = "main-thesis"
            main = "main.typ"
            root = "."
            files = ["chapters/ch1.typ"]
            inputs = { version = "1.0" }
        "#;
        let db = TinymistLockDatabase::parse(lock, Path::new("/thesis")).unwrap();
        let project = ProjectResolutionState::with_lock_database(cfg.project_resolution, db);

        let entry = project.effective_main(Path::new("/thesis/chapters/ch1.typ"));
        assert_eq!(entry, PathBuf::from("/thesis/main.typ"));

        let pdf_out = resolve_output_path(
            &cfg.output_path,
            cfg.root_path.as_deref().unwrap_or(Path::new("/thesis")),
            &entry,
            ExportFormat::Pdf(PdfStandard::PdfA3b).default_extension(),
        );
        assert_eq!(pdf_out, PathBuf::from("/thesis/out/main.pdf"));

        let invocation = build_compile_args(
            &cfg,
            &entry,
            &ExportFormat::Pdf(PdfStandard::PdfA3b),
            &pdf_out,
        )
        .unwrap();
        assert!(invocation.args.contains(&"a-3b".to_owned()));

        let mut spatial = PreviewSpatialIndex::new();
        spatial.insert_item(
            PageRect::new(0, 72.0, 72.0, 200.0, 24.0),
            SourceSpan {
                file: PathBuf::from("/thesis/chapters/ch1.typ"),
                start_byte: 0,
                end_byte: 18,
                line: 1,
                col: 1,
            },
            Some("Chapter One".to_owned()),
        );
        assert_eq!(spatial.hit_test(0, 100.0, 80.0).map(|s| s.line), Some(1));
        assert_eq!(spatial.search_preview_text("chapter").len(), 1);

        let gate = NetGate::new(NetworkMode::Offline);
        let pkg = PackageSpec::parse("@preview/cetz:0.3.2").unwrap();
        assert!(pkg.check_download_allowed(&gate).is_err());
    }
}
