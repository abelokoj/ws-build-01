//! Full `tinymist.*` configuration model and `.vscode/settings.json` importer.
//!
//! Provides 100% parity with Tinymist's workspace/user settings, including color inversion
//! strategies, preview scroll synchronization, formatter options, linting triggers, and
//! JSONC-tolerant import from existing VS Code configurations.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

/// Errors returned when parsing or serializing [`TinymistConfig`].
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Failed to parse the input JSON/JSONC document.
    #[error("failed to parse settings JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    /// The top-level JSON value was not an object.
    #[error("settings root must be a JSON object")]
    RootNotObject,
    /// A known `tinymist.*` setting had an invalid type or unrecognized variant.
    #[error("invalid value for setting `{key}`: {detail}")]
    InvalidSettingValue {
        /// Fully-qualified setting key (e.g. `"tinymist.exportPdf"`).
        key: String,
        /// Human-readable reason the value was rejected.
        detail: String,
    },
}

/// Strategy used to resolve the active Typst project entry point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectResolutionMode {
    /// Treat each open file independently unless pinned via `tinymist.pinMain`.
    #[default]
    SingleFile,
    /// Resolve multi-file roots and `sys.inputs` from `tinymist.lock`.
    LockDatabase,
}

/// Primary compilation output target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportTarget {
    /// Paged document layout (PDF, PNG, SVG, paged preview).
    #[default]
    Paged,
    /// Experimental HTML export target.
    Html,
    /// Multi-artifact bundle target.
    Bundle,
}

/// Controls whether Tinymist skips full layout compilation in favor of syntax-only checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyntaxOnlyMode {
    /// Always run in syntax-only mode.
    Enable,
    /// Switch to syntax-only mode when the system is on power-saving mode.
    OnPowerSaving,
    /// Run full compilation (default).
    #[default]
    Disable,
}

/// Automatic PDF export trigger policy (`tinymist.exportPdf`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportTrigger {
    /// Only export PDF when explicitly commanded by the user.
    #[default]
    Never,
    /// Export PDF whenever the document is saved.
    OnSave,
    /// Export PDF continuously on edits.
    OnType,
    /// Export PDF automatically once `#set document(title: ...)` is defined.
    OnDocumentHasTitle,
}

/// Where exported artifacts are opened after export completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShowExportFileIn {
    /// Open inside an Ecclesia Editor tab.
    #[default]
    EditorTab,
    /// Open using the operating system's default application.
    SystemDefault,
    /// Do not automatically open the exported file.
    None,
}

/// Formatter backend used for Typst source formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FormatterMode {
    /// Disable automatic formatting.
    Disable,
    /// Format with `typstyle` (recommended default).
    #[default]
    Typstyle,
    /// Format with legacy `typstfmt`.
    Typstfmt,
}

/// Semantic token highlighting toggle (`tinymist.semanticTokens`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SemanticTokensMode {
    /// Enable semantic token highlighting.
    #[default]
    Enable,
    /// Disable semantic token highlighting.
    Disable,
}

/// When Typst lint diagnostics are evaluated (`tinymist.lint.when`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LintWhen {
    /// Re-run linter continuously while typing.
    OnType,
    /// Re-run linter when saving the document.
    #[default]
    OnSave,
}

/// Symbol completion style (`tinymist.completion.symbol`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SymbolCompletionMode {
    /// Complete dot-separated symbol segments one step at a time (`arrow.` -> `r`).
    #[default]
    Step,
    /// Offer full symbol paths in a single completion step (`arrow.r.double`).
    Stepless,
}

/// Periscope rendered-preview hover configuration (`tinymist.hoverPeriscope`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HoverPeriscopeMode {
    /// Disable rendered preview thumbnails in hover tooltips.
    Disable,
    /// Enable periscope preview tooltips with default dimensions.
    #[default]
    Enable,
    /// Enable periscope preview tooltips with custom capture geometry.
    Custom {
        /// Vertical points captured above the cursor anchor.
        y_above: u32,
        /// Vertical points captured below the cursor anchor.
        y_below: u32,
        /// Render scale factor.
        scale: f32,
    },
}

/// Toggle for smart copy-and-paste asset handling (`tinymist.copyAndPaste`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CopyAndPasteMode {
    /// Disable smart Typst paste transformations.
    Disable,
    /// Enable smart Typst paste transformations.
    #[default]
    Enable,
}

/// Toggle for smart drag-and-drop asset insertion (`tinymist.dragAndDrop`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DragAndDropMode {
    /// Disable smart Typst drag-and-drop insertion.
    Disable,
    /// Enable smart Typst drag-and-drop insertion.
    #[default]
    Enable,
}

/// Bidirectional scroll synchronization policy between editor and preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewScrollSync {
    /// Do not automatically synchronize scroll positions.
    Never,
    /// Sync preview when editor selection changes via mouse click.
    OnSelectionChangeByMouse,
    /// Sync preview whenever the editor cursor moves.
    OnSelectionChangeByEditor,
    /// Sync editor when clicking or navigating inside the preview.
    OnSelectionChangeByPreview,
    /// Full bidirectional synchronization between editor and preview.
    #[default]
    OnSelectionChange,
}

/// Color inversion policy for an individual preview element category (e.g. `"rest"`, `"image"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InvertMode {
    /// Never invert colors for this element category.
    #[default]
    Never,
    /// Always invert colors for this element category.
    Always,
    /// Invert colors automatically when the editor UI uses a dark theme.
    Auto,
}

/// Current editor theme polarity used to evaluate [`InvertMode::Auto`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemePolarity {
    /// Light UI theme.
    Light,
    /// Dark UI theme.
    Dark,
}

/// Preview color inversion configuration (`tinymist.preview.invertColors`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewInvertColors {
    /// Never invert preview colors.
    #[default]
    Never,
    /// Always invert all preview colors.
    Always,
    /// Invert preview colors automatically in dark UI themes.
    Auto,
    /// Fine-grained per-element inversion rules (e.g. `rest: auto`, `image: never`).
    ElementStrategy(BTreeMap<String, InvertMode>),
}

impl PreviewInvertColors {
    /// Resolves whether a rendered element category (such as `"image"`, `"rest"`, or `"svg"`)
    /// should have its colors inverted under the given [`ThemePolarity`].
    #[must_use]
    pub fn should_invert(&self, element_kind: &str, theme: ThemePolarity) -> bool {
        let mode = match self {
            Self::Never => InvertMode::Never,
            Self::Always => InvertMode::Always,
            Self::Auto => InvertMode::Auto,
            Self::ElementStrategy(map) => map
                .get(element_kind)
                .or_else(|| map.get("rest"))
                .copied()
                .unwrap_or(InvertMode::Never),
        };
        match mode {
            InvertMode::Never => false,
            InvertMode::Always => true,
            InvertMode::Auto => theme == ThemePolarity::Dark,
        }
    }
}

/// Controls visibility of the compilation status indicator (`tinymist.compileStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompileStatusMode {
    /// Show compilation status in the status bar.
    #[default]
    Enable,
    /// Hide compilation status in the status bar.
    Disable,
}

/// Complete Tinymist configuration with 100% parity for every `tinymist.*` setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TinymistConfig {
    /// Optional workspace root directory passed as `--root` (`tinymist.rootPath`).
    pub root_path: Option<PathBuf>,
    /// Multi-file project resolution mode (`tinymist.projectResolution`).
    pub project_resolution: ProjectResolutionMode,
    /// Additional font directories scanned by Typst (`tinymist.fontPaths`).
    pub font_paths: Vec<PathBuf>,
    /// Whether system-installed fonts are loaded (`tinymist.systemFonts`).
    pub system_fonts: bool,
    /// Extra CLI arguments forwarded to Typst/Tinymist (`tinymist.typstExtraArgs`).
    pub typst_extra_args: Vec<String>,
    /// Primary compilation target (`tinymist.exportTarget`).
    pub export_target: ExportTarget,
    /// Syntax-only compilation mode (`tinymist.syntaxOnly`).
    pub syntax_only: SyntaxOnlyMode,
    /// Automatic PDF export trigger (`tinymist.exportPdf`).
    pub export_pdf: ExportTrigger,
    /// Output path template supporting `$root`, `$dir`, and `$name` (`tinymist.outputPath`).
    pub output_path: String,
    /// Where exported files should be revealed (`tinymist.showExportFileIn`).
    pub show_export_file_in: ShowExportFileIn,
    /// Typst formatter backend (`tinymist.formatterMode`).
    pub formatter_mode: FormatterMode,
    /// Maximum line width for formatting (`tinymist.formatterPrintWidth`).
    pub formatter_print_width: u32,
    /// Indentation width in spaces (`tinymist.formatterIndentSize`).
    pub formatter_indent_size: u32,
    /// Whether prose paragraphs are wrapped during formatting (`tinymist.formatterProseWrap`).
    pub formatter_prose_wrap: bool,
    /// Semantic token highlighting mode (`tinymist.semanticTokens`).
    pub semantic_tokens: SemanticTokensMode,
    /// Whether Typst lint checks are enabled (`tinymist.lint.enabled`).
    pub lint_enabled: bool,
    /// Trigger timing for Typst lint checks (`tinymist.lint.when`).
    pub lint_when: LintWhen,
    /// Whether postfix completions (e.g. `.rev`, `.len`) are offered (`tinymist.completion.postfix`).
    pub completion_postfix: bool,
    /// Symbol completion granularity (`tinymist.completion.symbol`).
    pub completion_symbol: SymbolCompletionMode,
    /// Trigger completion automatically inside snippet placeholders (`tinymist.completion.triggerOnSnippetPlaceholders`).
    pub completion_trigger_on_snippet_placeholders: bool,
    /// Hover periscope rendered preview configuration (`tinymist.hoverPeriscope`).
    pub hover_periscope: HoverPeriscopeMode,
    /// Render Typst documentation previews in hovers/completions (`tinymist.renderDocs`).
    pub render_docs: bool,
    /// Enable Typst smart `onEnter` list/comment/heading continuation (`tinymist.onEnterEvent`).
    pub on_enter_event: bool,
    /// Automatically continue `//` comments on newline (`tinymist.typingContinueCommentsOnNewline`).
    pub typing_continue_comments_on_newline: bool,
    /// Smart copy-and-paste asset handling (`tinymist.copyAndPaste`).
    pub copy_and_paste: CopyAndPasteMode,
    /// Smart drag-and-drop asset insertion (`tinymist.dragAndDrop`).
    pub drag_and_drop: DragAndDropMode,
    /// Bidirectional editor/preview scroll sync mode (`tinymist.preview.scrollSync`).
    pub preview_scroll_sync: PreviewScrollSync,
    /// Preview dark-mode color inversion strategy (`tinymist.preview.invertColors`).
    pub preview_invert_colors: PreviewInvertColors,
    /// Render live cursor position marker inside preview (`tinymist.preview.cursorIndicator`).
    pub preview_cursor_indicator: bool,
    /// Render only visible viewport pages/regions incrementally (`tinymist.preview.partialRendering`).
    pub preview_partial_rendering: bool,
    /// Status bar compilation indicator toggle (`tinymist.compileStatus`).
    pub compile_status: CompileStatusMode,
    /// Status bar display format string (`tinymist.statusBarFormat`).
    pub status_bar_format: String,
    /// Optional external `tinymist` sidecar binary override (`tinymist.serverPath`).
    pub server_path: Option<PathBuf>,
}

impl Default for TinymistConfig {
    fn default() -> Self {
        Self {
            root_path: None,
            project_resolution: ProjectResolutionMode::SingleFile,
            font_paths: Vec::new(),
            system_fonts: true,
            typst_extra_args: Vec::new(),
            export_target: ExportTarget::Paged,
            syntax_only: SyntaxOnlyMode::Disable,
            export_pdf: ExportTrigger::Never,
            output_path: "$root/$dir/$name".to_owned(),
            show_export_file_in: ShowExportFileIn::EditorTab,
            formatter_mode: FormatterMode::Typstyle,
            formatter_print_width: 120,
            formatter_indent_size: 2,
            formatter_prose_wrap: false,
            semantic_tokens: SemanticTokensMode::Enable,
            lint_enabled: false,
            lint_when: LintWhen::OnSave,
            completion_postfix: true,
            completion_symbol: SymbolCompletionMode::Step,
            completion_trigger_on_snippet_placeholders: false,
            hover_periscope: HoverPeriscopeMode::Enable,
            render_docs: true,
            on_enter_event: true,
            typing_continue_comments_on_newline: true,
            copy_and_paste: CopyAndPasteMode::Enable,
            drag_and_drop: DragAndDropMode::Enable,
            preview_scroll_sync: PreviewScrollSync::OnSelectionChange,
            preview_invert_colors: PreviewInvertColors::Never,
            preview_cursor_indicator: true,
            preview_partial_rendering: true,
            compile_status: CompileStatusMode::Enable,
            status_bar_format: "{compileStatus} {wordCount}".to_owned(),
            server_path: None,
        }
    }
}

impl TinymistConfig {
    /// Parses a VS Code `.vscode/settings.json` (JSON or JSONC with comments and trailing commas)
    /// and overlays all recognized `tinymist.*` settings onto [`TinymistConfig::default()`].
    ///
    /// Both flat dotted keys (`"tinymist.exportPdf": "onSave"`) and nested `"tinymist": { ... }`
    /// objects are supported. Non-Tinymist VS Code keys are ignored cleanly.
    pub fn from_vscode_settings_json(json_str: &str) -> Result<Self, ConfigError> {
        let stripped = strip_jsonc(json_str);
        let root: Value = serde_json::from_str(&stripped)?;
        let Some(obj) = root.as_object() else {
            return Err(ConfigError::RootNotObject);
        };

        let mut flat = Map::new();
        collect_tinymist_keys(obj, "", &mut flat);

        let mut config = Self::default();
        for (key, value) in &flat {
            config.apply_setting(key, value)?;
        }
        Ok(config)
    }

    /// Exports this configuration as a flat JSON object keyed by `tinymist.*` setting names,
    /// suitable for LSP `initializationOptions` or `.vscode/settings.json` export.
    #[must_use]
    pub fn to_vscode_settings_map(&self) -> Map<String, Value> {
        let mut map = Map::new();
        if let Some(root) = &self.root_path {
            map.insert(
                "tinymist.rootPath".to_owned(),
                Value::String(root.to_string_lossy().into_owned()),
            );
        }
        map.insert(
            "tinymist.projectResolution".to_owned(),
            Value::String(match self.project_resolution {
                ProjectResolutionMode::SingleFile => "singleFile".to_owned(),
                ProjectResolutionMode::LockDatabase => "lockDatabase".to_owned(),
            }),
        );
        map.insert(
            "tinymist.fontPaths".to_owned(),
            Value::Array(
                self.font_paths
                    .iter()
                    .map(|p| Value::String(p.to_string_lossy().into_owned()))
                    .collect(),
            ),
        );
        map.insert(
            "tinymist.systemFonts".to_owned(),
            Value::Bool(self.system_fonts),
        );
        map.insert(
            "tinymist.typstExtraArgs".to_owned(),
            Value::Array(
                self.typst_extra_args
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        map.insert(
            "tinymist.exportTarget".to_owned(),
            Value::String(match self.export_target {
                ExportTarget::Paged => "paged".to_owned(),
                ExportTarget::Html => "html".to_owned(),
                ExportTarget::Bundle => "bundle".to_owned(),
            }),
        );
        map.insert(
            "tinymist.syntaxOnly".to_owned(),
            Value::String(match self.syntax_only {
                SyntaxOnlyMode::Enable => "enable".to_owned(),
                SyntaxOnlyMode::OnPowerSaving => "onPowerSaving".to_owned(),
                SyntaxOnlyMode::Disable => "disable".to_owned(),
            }),
        );
        map.insert(
            "tinymist.exportPdf".to_owned(),
            Value::String(match self.export_pdf {
                ExportTrigger::Never => "never".to_owned(),
                ExportTrigger::OnSave => "onSave".to_owned(),
                ExportTrigger::OnType => "onType".to_owned(),
                ExportTrigger::OnDocumentHasTitle => "onDocumentHasTitle".to_owned(),
            }),
        );
        map.insert(
            "tinymist.outputPath".to_owned(),
            Value::String(self.output_path.clone()),
        );
        map.insert(
            "tinymist.showExportFileIn".to_owned(),
            Value::String(match self.show_export_file_in {
                ShowExportFileIn::EditorTab => "editorTab".to_owned(),
                ShowExportFileIn::SystemDefault => "systemDefault".to_owned(),
                ShowExportFileIn::None => "none".to_owned(),
            }),
        );
        map.insert(
            "tinymist.formatterMode".to_owned(),
            Value::String(match self.formatter_mode {
                FormatterMode::Disable => "disable".to_owned(),
                FormatterMode::Typstyle => "typstyle".to_owned(),
                FormatterMode::Typstfmt => "typstfmt".to_owned(),
            }),
        );
        map.insert(
            "tinymist.formatterPrintWidth".to_owned(),
            Value::from(self.formatter_print_width),
        );
        map.insert(
            "tinymist.formatterIndentSize".to_owned(),
            Value::from(self.formatter_indent_size),
        );
        map.insert(
            "tinymist.formatterProseWrap".to_owned(),
            Value::Bool(self.formatter_prose_wrap),
        );
        map.insert(
            "tinymist.semanticTokens".to_owned(),
            Value::String(match self.semantic_tokens {
                SemanticTokensMode::Enable => "enable".to_owned(),
                SemanticTokensMode::Disable => "disable".to_owned(),
            }),
        );
        map.insert(
            "tinymist.lint.enabled".to_owned(),
            Value::Bool(self.lint_enabled),
        );
        map.insert(
            "tinymist.lint.when".to_owned(),
            Value::String(match self.lint_when {
                LintWhen::OnType => "onType".to_owned(),
                LintWhen::OnSave => "onSave".to_owned(),
            }),
        );
        map.insert(
            "tinymist.completion.postfix".to_owned(),
            Value::Bool(self.completion_postfix),
        );
        map.insert(
            "tinymist.completion.symbol".to_owned(),
            Value::String(match self.completion_symbol {
                SymbolCompletionMode::Step => "step".to_owned(),
                SymbolCompletionMode::Stepless => "stepless".to_owned(),
            }),
        );
        map.insert(
            "tinymist.completion.triggerOnSnippetPlaceholders".to_owned(),
            Value::Bool(self.completion_trigger_on_snippet_placeholders),
        );
        map.insert(
            "tinymist.hoverPeriscope".to_owned(),
            match &self.hover_periscope {
                HoverPeriscopeMode::Disable => Value::String("disable".to_owned()),
                HoverPeriscopeMode::Enable => Value::String("enable".to_owned()),
                HoverPeriscopeMode::Custom {
                    y_above,
                    y_below,
                    scale,
                } => serde_json::json!({
                    "enable": true,
                    "yAbove": y_above,
                    "yBelow": y_below,
                    "scale": scale,
                }),
            },
        );
        map.insert(
            "tinymist.renderDocs".to_owned(),
            Value::Bool(self.render_docs),
        );
        map.insert(
            "tinymist.onEnterEvent".to_owned(),
            Value::Bool(self.on_enter_event),
        );
        map.insert(
            "tinymist.typingContinueCommentsOnNewline".to_owned(),
            Value::Bool(self.typing_continue_comments_on_newline),
        );
        map.insert(
            "tinymist.copyAndPaste".to_owned(),
            Value::String(match self.copy_and_paste {
                CopyAndPasteMode::Enable => "enable".to_owned(),
                CopyAndPasteMode::Disable => "disable".to_owned(),
            }),
        );
        map.insert(
            "tinymist.dragAndDrop".to_owned(),
            Value::String(match self.drag_and_drop {
                DragAndDropMode::Enable => "enable".to_owned(),
                DragAndDropMode::Disable => "disable".to_owned(),
            }),
        );
        map.insert(
            "tinymist.preview.scrollSync".to_owned(),
            Value::String(match self.preview_scroll_sync {
                PreviewScrollSync::Never => "never".to_owned(),
                PreviewScrollSync::OnSelectionChangeByMouse => {
                    "onSelectionChangeByMouse".to_owned()
                }
                PreviewScrollSync::OnSelectionChangeByEditor => {
                    "onSelectionChangeByEditor".to_owned()
                }
                PreviewScrollSync::OnSelectionChangeByPreview => {
                    "onSelectionChangeByPreview".to_owned()
                }
                PreviewScrollSync::OnSelectionChange => "onSelectionChange".to_owned(),
            }),
        );
        map.insert(
            "tinymist.preview.invertColors".to_owned(),
            match &self.preview_invert_colors {
                PreviewInvertColors::Never => Value::String("never".to_owned()),
                PreviewInvertColors::Always => Value::String("always".to_owned()),
                PreviewInvertColors::Auto => Value::String("auto".to_owned()),
                PreviewInvertColors::ElementStrategy(strategy) => {
                    let mut inner = Map::new();
                    for (elem, mode) in strategy {
                        let mode_str = match mode {
                            InvertMode::Never => "never",
                            InvertMode::Always => "always",
                            InvertMode::Auto => "auto",
                        };
                        inner.insert(elem.clone(), Value::String(mode_str.to_owned()));
                    }
                    Value::Object(inner)
                }
            },
        );
        map.insert(
            "tinymist.preview.cursorIndicator".to_owned(),
            Value::Bool(self.preview_cursor_indicator),
        );
        map.insert(
            "tinymist.preview.partialRendering".to_owned(),
            Value::Bool(self.preview_partial_rendering),
        );
        map.insert(
            "tinymist.compileStatus".to_owned(),
            Value::String(match self.compile_status {
                CompileStatusMode::Enable => "enable".to_owned(),
                CompileStatusMode::Disable => "disable".to_owned(),
            }),
        );
        map.insert(
            "tinymist.statusBarFormat".to_owned(),
            Value::String(self.status_bar_format.clone()),
        );
        if let Some(server) = &self.server_path {
            map.insert(
                "tinymist.serverPath".to_owned(),
                Value::String(server.to_string_lossy().into_owned()),
            );
        }
        map
    }

    fn apply_setting(&mut self, key: &str, value: &Value) -> Result<(), ConfigError> {
        match key {
            "tinymist.rootPath" => {
                self.root_path = parse_opt_path(key, value)?;
            }
            "tinymist.projectResolution" => {
                self.project_resolution = match expect_str(key, value)? {
                    "singleFile" => ProjectResolutionMode::SingleFile,
                    "lockDatabase" => ProjectResolutionMode::LockDatabase,
                    other => {
                        return Err(invalid(
                            key,
                            format!("expected `singleFile` or `lockDatabase`, got `{other}`"),
                        ));
                    }
                };
            }
            "tinymist.fontPaths" => {
                self.font_paths = parse_string_vec(key, value)?
                    .into_iter()
                    .map(PathBuf::from)
                    .collect();
            }
            "tinymist.systemFonts" => {
                self.system_fonts = expect_bool(key, value)?;
            }
            "tinymist.typstExtraArgs" => {
                self.typst_extra_args = parse_string_vec(key, value)?;
            }
            "tinymist.exportTarget" => {
                self.export_target = match expect_str(key, value)? {
                    "paged" => ExportTarget::Paged,
                    "html" => ExportTarget::Html,
                    "bundle" => ExportTarget::Bundle,
                    other => {
                        return Err(invalid(
                            key,
                            format!("expected `paged`, `html`, or `bundle`, got `{other}`"),
                        ));
                    }
                };
            }
            "tinymist.syntaxOnly" => {
                self.syntax_only = match value {
                    Value::Bool(true) => SyntaxOnlyMode::Enable,
                    Value::Bool(false) => SyntaxOnlyMode::Disable,
                    Value::String(s) => match s.as_str() {
                        "enable" => SyntaxOnlyMode::Enable,
                        "onPowerSaving" => SyntaxOnlyMode::OnPowerSaving,
                        "disable" => SyntaxOnlyMode::Disable,
                        other => {
                            return Err(invalid(
                                key,
                                format!(
                                    "expected `enable`, `onPowerSaving`, or `disable`, got `{other}`"
                                ),
                            ));
                        }
                    },
                    _ => return Err(invalid(key, "expected string or boolean".to_owned())),
                };
            }
            "tinymist.exportPdf" => {
                self.export_pdf = match expect_str(key, value)? {
                    "never" => ExportTrigger::Never,
                    "onSave" => ExportTrigger::OnSave,
                    "onType" => ExportTrigger::OnType,
                    "onDocumentHasTitle" => ExportTrigger::OnDocumentHasTitle,
                    other => {
                        return Err(invalid(
                            key,
                            format!(
                                "expected `never`, `onSave`, `onType`, or `onDocumentHasTitle`, got `{other}`"
                            ),
                        ));
                    }
                };
            }
            "tinymist.outputPath" => {
                self.output_path = expect_str(key, value)?.to_owned();
            }
            "tinymist.showExportFileIn" => {
                self.show_export_file_in = match expect_str(key, value)? {
                    "editorTab" => ShowExportFileIn::EditorTab,
                    "systemDefault" => ShowExportFileIn::SystemDefault,
                    "none" => ShowExportFileIn::None,
                    other => {
                        return Err(invalid(
                            key,
                            format!(
                                "expected `editorTab`, `systemDefault`, or `none`, got `{other}`"
                            ),
                        ));
                    }
                };
            }
            "tinymist.formatterMode" => {
                self.formatter_mode = match expect_str(key, value)? {
                    "disable" => FormatterMode::Disable,
                    "typstyle" => FormatterMode::Typstyle,
                    "typstfmt" => FormatterMode::Typstfmt,
                    other => {
                        return Err(invalid(
                            key,
                            format!("expected `disable`, `typstyle`, or `typstfmt`, got `{other}`"),
                        ));
                    }
                };
            }
            "tinymist.formatterPrintWidth" => {
                self.formatter_print_width = expect_u32(key, value)?;
            }
            "tinymist.formatterIndentSize" => {
                self.formatter_indent_size = expect_u32(key, value)?;
            }
            "tinymist.formatterProseWrap" => {
                self.formatter_prose_wrap = expect_bool(key, value)?;
            }
            "tinymist.semanticTokens" => {
                self.semantic_tokens = match value {
                    Value::Bool(true) => SemanticTokensMode::Enable,
                    Value::Bool(false) => SemanticTokensMode::Disable,
                    Value::String(s) => match s.as_str() {
                        "enable" => SemanticTokensMode::Enable,
                        "disable" => SemanticTokensMode::Disable,
                        other => {
                            return Err(invalid(
                                key,
                                format!("expected `enable` or `disable`, got `{other}`"),
                            ));
                        }
                    },
                    _ => return Err(invalid(key, "expected string or boolean".to_owned())),
                };
            }
            "tinymist.lint.enabled" => {
                self.lint_enabled = expect_bool(key, value)?;
            }
            "tinymist.lint.when" => {
                self.lint_when = match expect_str(key, value)? {
                    "onType" => LintWhen::OnType,
                    "onSave" => LintWhen::OnSave,
                    other => {
                        return Err(invalid(
                            key,
                            format!("expected `onType` or `onSave`, got `{other}`"),
                        ));
                    }
                };
            }
            "tinymist.completion.postfix" => {
                self.completion_postfix = expect_bool(key, value)?;
            }
            "tinymist.completion.symbol" => {
                self.completion_symbol = match expect_str(key, value)? {
                    "step" => SymbolCompletionMode::Step,
                    "stepless" => SymbolCompletionMode::Stepless,
                    other => {
                        return Err(invalid(
                            key,
                            format!("expected `step` or `stepless`, got `{other}`"),
                        ));
                    }
                };
            }
            "tinymist.completion.triggerOnSnippetPlaceholders" => {
                self.completion_trigger_on_snippet_placeholders = expect_bool(key, value)?;
            }
            "tinymist.hoverPeriscope" => {
                self.hover_periscope = parse_hover_periscope(key, value)?;
            }
            "tinymist.renderDocs" => {
                self.render_docs = expect_bool(key, value)?;
            }
            "tinymist.onEnterEvent" => {
                self.on_enter_event = expect_bool(key, value)?;
            }
            "tinymist.typingContinueCommentsOnNewline" => {
                self.typing_continue_comments_on_newline = expect_bool(key, value)?;
            }
            "tinymist.copyAndPaste" => {
                self.copy_and_paste = match value {
                    Value::Bool(true) => CopyAndPasteMode::Enable,
                    Value::Bool(false) => CopyAndPasteMode::Disable,
                    Value::String(s) => match s.as_str() {
                        "enable" => CopyAndPasteMode::Enable,
                        "disable" => CopyAndPasteMode::Disable,
                        other => {
                            return Err(invalid(
                                key,
                                format!("expected `enable` or `disable`, got `{other}`"),
                            ));
                        }
                    },
                    _ => return Err(invalid(key, "expected string or boolean".to_owned())),
                };
            }
            "tinymist.dragAndDrop" => {
                self.drag_and_drop = match value {
                    Value::Bool(true) => DragAndDropMode::Enable,
                    Value::Bool(false) => DragAndDropMode::Disable,
                    Value::String(s) => match s.as_str() {
                        "enable" => DragAndDropMode::Enable,
                        "disable" => DragAndDropMode::Disable,
                        other => {
                            return Err(invalid(
                                key,
                                format!("expected `enable` or `disable`, got `{other}`"),
                            ));
                        }
                    },
                    _ => return Err(invalid(key, "expected string or boolean".to_owned())),
                };
            }
            "tinymist.preview.scrollSync" => {
                self.preview_scroll_sync = match expect_str(key, value)? {
                    "never" => PreviewScrollSync::Never,
                    "onSelectionChangeByMouse" => PreviewScrollSync::OnSelectionChangeByMouse,
                    "onSelectionChangeByEditor" => PreviewScrollSync::OnSelectionChangeByEditor,
                    "onSelectionChangeByPreview" => PreviewScrollSync::OnSelectionChangeByPreview,
                    "onSelectionChange" => PreviewScrollSync::OnSelectionChange,
                    other => {
                        return Err(invalid(
                            key,
                            format!("unrecognized preview scrollSync mode `{other}`"),
                        ));
                    }
                };
            }
            "tinymist.preview.invertColors" => {
                self.preview_invert_colors = parse_invert_colors(key, value)?;
            }
            "tinymist.preview.cursorIndicator" => {
                self.preview_cursor_indicator = expect_bool(key, value)?;
            }
            "tinymist.preview.partialRendering" => {
                self.preview_partial_rendering = expect_bool(key, value)?;
            }
            "tinymist.compileStatus" => {
                self.compile_status = match value {
                    Value::Bool(true) => CompileStatusMode::Enable,
                    Value::Bool(false) => CompileStatusMode::Disable,
                    Value::String(s) => match s.as_str() {
                        "enable" => CompileStatusMode::Enable,
                        "disable" => CompileStatusMode::Disable,
                        other => {
                            return Err(invalid(
                                key,
                                format!("expected `enable` or `disable`, got `{other}`"),
                            ));
                        }
                    },
                    _ => return Err(invalid(key, "expected string or boolean".to_owned())),
                };
            }
            "tinymist.statusBarFormat" => {
                self.status_bar_format = expect_str(key, value)?.to_owned();
            }
            "tinymist.serverPath" => {
                self.server_path = parse_opt_path(key, value)?;
            }
            unknown => {
                log::debug!("ignoring unrecognized tinymist setting `{unknown}`");
            }
        }
        Ok(())
    }
}

fn collect_tinymist_keys(obj: &Map<String, Value>, prefix: &str, out: &mut Map<String, Value>) {
    for (k, v) in obj {
        let full_key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };

        if (full_key == "tinymist"
            || (full_key.starts_with("tinymist.")
                && matches!(
                    full_key.as_str(),
                    "tinymist.lint" | "tinymist.completion" | "tinymist.preview"
                )))
            && let Some(child) = v.as_object()
        {
            collect_tinymist_keys(child, &full_key, out);
            continue;
        }

        if full_key.starts_with("tinymist.") {
            out.insert(full_key, v.clone());
        }
    }
}

fn invalid(key: &str, detail: String) -> ConfigError {
    ConfigError::InvalidSettingValue {
        key: key.to_owned(),
        detail,
    }
}

fn expect_str<'a>(key: &str, value: &'a Value) -> Result<&'a str, ConfigError> {
    value
        .as_str()
        .ok_or_else(|| invalid(key, "expected string".to_owned()))
}

fn expect_bool(key: &str, value: &Value) -> Result<bool, ConfigError> {
    value
        .as_bool()
        .ok_or_else(|| invalid(key, "expected boolean".to_owned()))
}

fn expect_u32(key: &str, value: &Value) -> Result<u32, ConfigError> {
    let raw = value
        .as_u64()
        .ok_or_else(|| invalid(key, "expected non-negative integer".to_owned()))?;
    u32::try_from(raw).map_err(|_| invalid(key, format!("integer `{raw}` out of u32 range")))
}

fn parse_opt_path(key: &str, value: &Value) -> Result<Option<PathBuf>, ConfigError> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => Ok(Some(PathBuf::from(s))),
        _ => Err(invalid(key, "expected string path or null".to_owned())),
    }
}

fn parse_string_vec(key: &str, value: &Value) -> Result<Vec<String>, ConfigError> {
    let arr = value
        .as_array()
        .ok_or_else(|| invalid(key, "expected array of strings".to_owned()))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| invalid(key, "all array items must be strings".to_owned()))?;
        out.push(s.to_owned());
    }
    Ok(out)
}

fn parse_hover_periscope(key: &str, value: &Value) -> Result<HoverPeriscopeMode, ConfigError> {
    match value {
        Value::Bool(true) => Ok(HoverPeriscopeMode::Enable),
        Value::Bool(false) => Ok(HoverPeriscopeMode::Disable),
        Value::String(s) => match s.as_str() {
            "enable" => Ok(HoverPeriscopeMode::Enable),
            "disable" => Ok(HoverPeriscopeMode::Disable),
            other => Err(invalid(
                key,
                format!("expected `enable` or `disable`, got `{other}`"),
            )),
        },
        Value::Object(map) => {
            if map.get("enable").and_then(Value::as_bool) == Some(false) {
                return Ok(HoverPeriscopeMode::Disable);
            }
            let y_above = map
                .get("yAbove")
                .map(|v| expect_u32(key, v))
                .transpose()?
                .unwrap_or(55);
            let y_below = map
                .get("yBelow")
                .map(|v| expect_u32(key, v))
                .transpose()?
                .unwrap_or(55);
            let scale = match map.get("scale") {
                None => 1.5_f32,
                Some(val) => {
                    let raw = val.as_f64().ok_or_else(|| {
                        invalid(key, "`scale` must be a positive finite number".to_owned())
                    })?;
                    let as_f32 = raw as f32;
                    if !raw.is_finite() || !as_f32.is_finite() || as_f32 <= 0.0 {
                        return Err(invalid(
                            key,
                            format!("`scale` must be a positive finite number, got `{raw}`"),
                        ));
                    }
                    as_f32
                }
            };
            Ok(HoverPeriscopeMode::Custom {
                y_above,
                y_below,
                scale,
            })
        }
        _ => Err(invalid(
            key,
            "expected boolean, string, or periscope config object".to_owned(),
        )),
    }
}

fn parse_invert_mode(key: &str, value: &Value) -> Result<InvertMode, ConfigError> {
    match expect_str(key, value)? {
        "never" => Ok(InvertMode::Never),
        "always" => Ok(InvertMode::Always),
        "auto" => Ok(InvertMode::Auto),
        other => Err(invalid(
            key,
            format!("expected `never`, `always`, or `auto`, got `{other}`"),
        )),
    }
}

fn parse_invert_colors(key: &str, value: &Value) -> Result<PreviewInvertColors, ConfigError> {
    match value {
        Value::String(s) => match s.as_str() {
            "never" => Ok(PreviewInvertColors::Never),
            "always" => Ok(PreviewInvertColors::Always),
            "auto" => Ok(PreviewInvertColors::Auto),
            other => Err(invalid(
                key,
                format!("expected `never`, `always`, `auto`, or strategy map, got `{other}`"),
            )),
        },
        Value::Object(map) => {
            let mut strategy = BTreeMap::new();
            for (elem, mode_val) in map {
                strategy.insert(elem.clone(), parse_invert_mode(key, mode_val)?);
            }
            Ok(PreviewInvertColors::ElementStrategy(strategy))
        }
        _ => Err(invalid(
            key,
            "expected string or per-element inversion strategy object".to_owned(),
        )),
    }
}

/// Strips `//` line comments, `/* ... */` block comments, and trailing commas from JSONC
/// so real-world `.vscode/settings.json` files parse cleanly with `serde_json`.
fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut without_comments = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let ch = bytes[i];
        if in_string {
            if let Some(c) = input[i..].chars().next() {
                without_comments.push(c);
                i += c.len_utf8();
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    in_string = false;
                }
            } else {
                break;
            }
            continue;
        }

        if ch == b'"' {
            in_string = true;
            without_comments.push('"');
            i += 1;
            continue;
        }

        if ch == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if ch == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }

        if let Some(c) = input[i..].chars().next() {
            without_comments.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }

    // Remove trailing commas before `}` or `]` outside strings.
    let chars: Vec<char> = without_comments.chars().collect();
    let mut cleaned = String::with_capacity(without_comments.len());
    let mut idx = 0;
    in_string = false;
    escaped = false;

    while idx < chars.len() {
        let c = chars[idx];
        if in_string {
            cleaned.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            idx += 1;
            continue;
        }

        if c == '"' {
            in_string = true;
            cleaned.push(c);
            idx += 1;
            continue;
        }

        if c == ',' {
            let mut lookahead = idx + 1;
            while lookahead < chars.len() && chars[lookahead].is_whitespace() {
                lookahead += 1;
            }
            if lookahead < chars.len() && matches!(chars[lookahead], '}' | ']') {
                idx += 1;
                continue;
            }
        }

        cleaned.push(c);
        idx += 1;
    }

    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_vscode_settings_jsonc_with_element_inversion() {
        let jsonc = r#"{
            // Non-tinymist VS Code settings are ignored
            "editor.fontSize": 14,
            "tinymist.rootPath": "/workspace/thesis",
            "tinymist.projectResolution": "lockDatabase",
            "tinymist.fontPaths": ["fonts/custom", "assets/type"],
            "tinymist.systemFonts": false,
            "tinymist.typstExtraArgs": ["--input", "draft=true"],
            "tinymist.exportTarget": "html",
            "tinymist.syntaxOnly": "onPowerSaving",
            "tinymist.exportPdf": "onDocumentHasTitle",
            "tinymist.outputPath": "$root/build/$dir/$name",
            "tinymist.showExportFileIn": "systemDefault",
            "tinymist.formatterMode": "typstfmt",
            "tinymist.formatterPrintWidth": 100,
            "tinymist.formatterIndentSize": 4,
            "tinymist.formatterProseWrap": true,
            "tinymist.semanticTokens": "disable",
            "tinymist.lint.enabled": true,
            "tinymist.lint.when": "onType",
            "tinymist.completion.postfix": false,
            "tinymist.completion.symbol": "stepless",
            "tinymist.completion.triggerOnSnippetPlaceholders": true,
            "tinymist.hoverPeriscope": { "enable": true, "yAbove": 40, "yBelow": 60, "scale": 2.0 },
            "tinymist.renderDocs": false,
            "tinymist.onEnterEvent": false,
            "tinymist.typingContinueCommentsOnNewline": false,
            "tinymist.copyAndPaste": "disable",
            "tinymist.dragAndDrop": "disable",
            "tinymist.preview.scrollSync": "onSelectionChangeByMouse",
            /* Per-element color inversion strategy */
            "tinymist.preview.invertColors": {
                "rest": "auto",
                "image": "never",
                "vector": "always",
            },
            "tinymist.preview.cursorIndicator": false,
            "tinymist.preview.partialRendering": false,
            "tinymist.compileStatus": "disable",
            "tinymist.statusBarFormat": "{compileStatus}",
            "tinymist.serverPath": "/opt/bin/tinymist",
        }"#;

        let cfg = TinymistConfig::from_vscode_settings_json(jsonc).unwrap();
        assert_eq!(cfg.root_path, Some(PathBuf::from("/workspace/thesis")));
        assert_eq!(cfg.project_resolution, ProjectResolutionMode::LockDatabase);
        assert_eq!(cfg.font_paths.len(), 2);
        assert!(!cfg.system_fonts);
        assert_eq!(cfg.typst_extra_args, vec!["--input", "draft=true"]);
        assert_eq!(cfg.export_target, ExportTarget::Html);
        assert_eq!(cfg.syntax_only, SyntaxOnlyMode::OnPowerSaving);
        assert_eq!(cfg.export_pdf, ExportTrigger::OnDocumentHasTitle);
        assert_eq!(cfg.output_path, "$root/build/$dir/$name");
        assert_eq!(cfg.show_export_file_in, ShowExportFileIn::SystemDefault);
        assert_eq!(cfg.formatter_mode, FormatterMode::Typstfmt);
        assert_eq!(cfg.formatter_print_width, 100);
        assert_eq!(cfg.formatter_indent_size, 4);
        assert!(cfg.formatter_prose_wrap);
        assert_eq!(cfg.semantic_tokens, SemanticTokensMode::Disable);
        assert!(cfg.lint_enabled);
        assert_eq!(cfg.lint_when, LintWhen::OnType);
        assert!(!cfg.completion_postfix);
        assert_eq!(cfg.completion_symbol, SymbolCompletionMode::Stepless);
        assert!(cfg.completion_trigger_on_snippet_placeholders);
        assert_eq!(
            cfg.hover_periscope,
            HoverPeriscopeMode::Custom {
                y_above: 40,
                y_below: 60,
                scale: 2.0,
            }
        );
        assert!(!cfg.render_docs);
        assert!(!cfg.on_enter_event);
        assert!(!cfg.typing_continue_comments_on_newline);
        assert_eq!(cfg.copy_and_paste, CopyAndPasteMode::Disable);
        assert_eq!(cfg.drag_and_drop, DragAndDropMode::Disable);
        assert_eq!(
            cfg.preview_scroll_sync,
            PreviewScrollSync::OnSelectionChangeByMouse
        );
        assert!(
            cfg.preview_invert_colors
                .should_invert("text", ThemePolarity::Dark)
        );
        assert!(
            !cfg.preview_invert_colors
                .should_invert("text", ThemePolarity::Light)
        );
        assert!(
            !cfg.preview_invert_colors
                .should_invert("image", ThemePolarity::Dark)
        );
        assert!(
            cfg.preview_invert_colors
                .should_invert("vector", ThemePolarity::Light)
        );
        assert!(!cfg.preview_cursor_indicator);
        assert!(!cfg.preview_partial_rendering);
        assert_eq!(cfg.compile_status, CompileStatusMode::Disable);
        assert_eq!(cfg.status_bar_format, "{compileStatus}");
        assert_eq!(cfg.server_path, Some(PathBuf::from("/opt/bin/tinymist")));
    }

    #[test]
    fn round_trips_nested_settings_and_export_map() {
        let nested = r#"{
            "tinymist": {
                "exportPdf": "onSave",
                "preview": {
                    "invertColors": "auto",
                    "cursorIndicator": true
                },
                "lint": {
                    "enabled": true,
                    "when": "onSave"
                }
            }
        }"#;
        let cfg = TinymistConfig::from_vscode_settings_json(nested).unwrap();
        assert_eq!(cfg.export_pdf, ExportTrigger::OnSave);
        assert_eq!(cfg.preview_invert_colors, PreviewInvertColors::Auto);
        assert!(cfg.lint_enabled);

        let exported = serde_json::to_string(&cfg.to_vscode_settings_map()).unwrap();
        let reparsed = TinymistConfig::from_vscode_settings_json(&exported).unwrap();
        assert_eq!(cfg, reparsed);
    }

    #[test]
    fn rejects_invalid_hover_periscope_scale_values() {
        for bad_json in [
            r#"{ "tinymist.hoverPeriscope": { "scale": "two" } }"#,
            r#"{ "tinymist.hoverPeriscope": { "scale": null } }"#,
            r#"{ "tinymist.hoverPeriscope": { "scale": 0 } }"#,
            r#"{ "tinymist.hoverPeriscope": { "scale": -1.5 } }"#,
            r#"{ "tinymist.hoverPeriscope": { "scale": 1e308 } }"#,
        ] {
            let err = TinymistConfig::from_vscode_settings_json(bad_json);
            assert!(
                matches!(err, Err(ConfigError::InvalidSettingValue { .. })),
                "expected invalid scale rejection for `{bad_json}`"
            );
        }
    }
}
