//! LSP 3.17 and 3.18 typed protocol models and the multi-server multiplexer ([`MultiServerHub`]).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Zero-based line and character position in a text document.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct LspPosition {
    /// Zero-based line index.
    pub line: u32,
    /// Zero-based character offset on the line (unit determined by [`PositionEncodingKind`]).
    pub character: u32,
}

impl LspPosition {
    /// Creates a new [`LspPosition`].
    #[must_use]
    pub const fn new(line: u32, character: u32) -> Self {
        Self { line, character }
    }
}

/// Half-open `[start, end)` range in a text document.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct LspRange {
    /// Inclusive start position.
    pub start: LspPosition,
    /// Exclusive end position.
    pub end: LspPosition,
}

impl LspRange {
    /// Creates a new [`LspRange`].
    #[must_use]
    pub const fn new(start: LspPosition, end: LspPosition) -> Self {
        Self { start, end }
    }

    /// Returns `true` if `position` falls within `[start, end]` (inclusive of `end` when empty).
    #[must_use]
    pub fn contains(&self, position: LspPosition) -> bool {
        if self.start == self.end {
            position == self.start
        } else {
            position >= self.start && position < self.end
        }
    }

    /// Returns `true` if two ranges overlap.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

/// Document URI paired with a range inside that document.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LspLocation {
    /// Document URI (e.g., `file:///workspace/src/main.rs`).
    pub uri: String,
    /// Range within the target document.
    pub range: LspRange,
}

/// Markup format advertised by LSP 3.17/3.18 documentation and diagnostic messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MarkupKind {
    /// Plain unformatted text.
    #[serde(rename = "plaintext")]
    PlainText,
    /// Markdown formatted content.
    #[serde(rename = "markdown")]
    Markdown,
}

/// Rich formatted text payload (`MarkupContent` in LSP 3.17/3.18).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MarkupContent {
    /// Format of `value`.
    pub kind: MarkupKind,
    /// Content string.
    pub value: String,
}

impl MarkupContent {
    /// Creates a plain-text [`MarkupContent`].
    #[must_use]
    pub fn plaintext(value: impl Into<String>) -> Self {
        Self {
            kind: MarkupKind::PlainText,
            value: value.into(),
        }
    }

    /// Creates a Markdown [`MarkupContent`].
    #[must_use]
    pub fn markdown(value: impl Into<String>) -> Self {
        Self {
            kind: MarkupKind::Markdown,
            value: value.into(),
        }
    }
}

/// Text payload accepting either a plain string or structured [`MarkupContent`].
///
/// Used both for documentation fields and for LSP 3.18 `Diagnostic.message`, which
/// extends LSP 3.17 plain strings with rich [`MarkupContent`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MarkupOrString {
    /// Plain unformatted string.
    Plain(String),
    /// Rich markup content (LSP 3.18 diagnostic messages, hover, completion docs).
    Markup(MarkupContent),
}

impl MarkupOrString {
    /// Returns the underlying textual body regardless of markup kind.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Plain(text) => text.as_str(),
            Self::Markup(markup) => markup.value.as_str(),
        }
    }

    /// Returns `true` when this payload carries structured [`MarkupContent`].
    #[must_use]
    pub const fn is_markup(&self) -> bool {
        matches!(self, Self::Markup(_))
    }
}

impl From<String> for MarkupOrString {
    fn from(value: String) -> Self {
        Self::Plain(value)
    }
}

impl From<&str> for MarkupOrString {
    fn from(value: &str) -> Self {
        Self::Plain(value.to_owned())
    }
}

impl From<MarkupContent> for MarkupOrString {
    fn from(value: MarkupContent) -> Self {
        Self::Markup(value)
    }
}

/// LSP diagnostic severity level (1 = Error .. 4 = Hint).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum DiagnosticSeverity {
    /// Fatal or compile error (`1`).
    Error = 1,
    /// Compiler or lint warning (`2`).
    Warning = 2,
    /// Informational message (`3`).
    Information = 3,
    /// Subtle suggestion or hint (`4`).
    Hint = 4,
}

impl Serialize for DiagnosticSeverity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for DiagnosticSeverity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self::Error),
            2 => Ok(Self::Warning),
            3 => Ok(Self::Information),
            4 => Ok(Self::Hint),
            other => Err(serde::de::Error::custom(format!(
                "invalid LSP DiagnosticSeverity value: {other}"
            ))),
        }
    }
}

/// Additional diagnostic classification tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DiagnosticTag {
    /// Unused or unnecessary code (`1`).
    Unnecessary = 1,
    /// Deprecated or obsolete API usage (`2`).
    Deprecated = 2,
}

impl Serialize for DiagnosticTag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for DiagnosticTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self::Unnecessary),
            2 => Ok(Self::Deprecated),
            other => Err(serde::de::Error::custom(format!(
                "invalid LSP DiagnosticTag value: {other}"
            ))),
        }
    }
}

/// Numeric or string diagnostic identifier (e.g., `"E0382"` or `2322`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DiagnosticCode {
    /// Numeric diagnostic code.
    Int(i64),
    /// String diagnostic code.
    String(String),
}

/// Secondary location and explanation linked to a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiagnosticRelatedInformation {
    /// Secondary source location.
    pub location: LspLocation,
    /// Explanatory message for the related location.
    pub message: String,
}

/// LSP 3.17 / 3.18 diagnostic with full [`MarkupContent`] message support.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnostic {
    /// Range in the document to which this diagnostic applies.
    pub range: LspRange,
    /// Diagnostic severity (defaults to error when omitted by a server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<DiagnosticSeverity>,
    /// Machine-readable diagnostic code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<DiagnosticCode>,
    /// Producing tool or server source label (e.g., `"rustc"`, `"clippy"`, `"typos"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Human-readable message: plain string (LSP 3.17) or [`MarkupContent`] (LSP 3.18).
    pub message: MarkupOrString,
    /// Optional metadata tags (`Unnecessary`, `Deprecated`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<DiagnosticTag>,
    /// Optional secondary locations referenced by this diagnostic.
    #[serde(
        default,
        rename = "relatedInformation",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub related_information: Vec<DiagnosticRelatedInformation>,
    /// Originating server ID populated by [`MultiServerHub`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
}

/// LSP completion item kind (1..=25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CompletionItemKind {
    /// Plain text (`1`).
    Text = 1,
    /// Method (`2`).
    Method = 2,
    /// Function (`3`).
    Function = 3,
    /// Constructor (`4`).
    Constructor = 4,
    /// Field (`5`).
    Field = 5,
    /// Variable (`6`).
    Variable = 6,
    /// Class (`7`).
    Class = 7,
    /// Interface (`8`).
    Interface = 8,
    /// Module (`9`).
    Module = 9,
    /// Property (`10`).
    Property = 10,
    /// Unit (`11`).
    Unit = 11,
    /// Value (`12`).
    Value = 12,
    /// Enum (`13`).
    Enum = 13,
    /// Keyword (`14`).
    Keyword = 14,
    /// Snippet (`15`).
    Snippet = 15,
    /// Color (`16`).
    Color = 16,
    /// File (`17`).
    File = 17,
    /// Reference (`18`).
    Reference = 18,
    /// Folder (`19`).
    Folder = 19,
    /// Enum member (`20`).
    EnumMember = 20,
    /// Constant (`21`).
    Constant = 21,
    /// Struct (`22`).
    Struct = 22,
    /// Event (`23`).
    Event = 23,
    /// Operator (`24`).
    Operator = 24,
    /// Type parameter (`25`).
    TypeParameter = 25,
}

impl Serialize for CompletionItemKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for CompletionItemKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self::Text),
            2 => Ok(Self::Method),
            3 => Ok(Self::Function),
            4 => Ok(Self::Constructor),
            5 => Ok(Self::Field),
            6 => Ok(Self::Variable),
            7 => Ok(Self::Class),
            8 => Ok(Self::Interface),
            9 => Ok(Self::Module),
            10 => Ok(Self::Property),
            11 => Ok(Self::Unit),
            12 => Ok(Self::Value),
            13 => Ok(Self::Enum),
            14 => Ok(Self::Keyword),
            15 => Ok(Self::Snippet),
            16 => Ok(Self::Color),
            17 => Ok(Self::File),
            18 => Ok(Self::Reference),
            19 => Ok(Self::Folder),
            20 => Ok(Self::EnumMember),
            21 => Ok(Self::Constant),
            22 => Ok(Self::Struct),
            23 => Ok(Self::Event),
            24 => Ok(Self::Operator),
            25 => Ok(Self::TypeParameter),
            other => Err(serde::de::Error::custom(format!(
                "invalid LSP CompletionItemKind value: {other}"
            ))),
        }
    }
}

/// Format of text inserted by a [`CompletionItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum InsertTextFormat {
    /// Literal plain text (`1`).
    PlainText = 1,
    /// TextMate/LSP snippet syntax (`2`).
    Snippet = 2,
}

impl Serialize for InsertTextFormat {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for InsertTextFormat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self::PlainText),
            2 => Ok(Self::Snippet),
            other => Err(serde::de::Error::custom(format!(
                "invalid LSP InsertTextFormat value: {other}"
            ))),
        }
    }
}

/// Single range replacement edit within a text document.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextEdit {
    /// Range to replace.
    pub range: LspRange,
    /// Replacement text.
    #[serde(rename = "newText")]
    pub new_text: String,
}

/// Standard LSP completion candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionItem {
    /// Display label and default inserted text.
    pub label: String,
    /// Semantic kind of completion item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CompletionItemKind>,
    /// Short type signature or detail text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Extended documentation (plain string or [`MarkupContent`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<MarkupOrString>,
    /// Sort key overriding `label`.
    #[serde(default, rename = "sortText", skip_serializing_if = "Option::is_none")]
    pub sort_text: Option<String>,
    /// Filter key overriding `label`.
    #[serde(
        default,
        rename = "filterText",
        skip_serializing_if = "Option::is_none"
    )]
    pub filter_text: Option<String>,
    /// Explicit text inserted on acceptance.
    #[serde(
        default,
        rename = "insertText",
        skip_serializing_if = "Option::is_none"
    )]
    pub insert_text: Option<String>,
    /// Interpretation format of `insert_text`.
    #[serde(
        default,
        rename = "insertTextFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub insert_text_format: Option<InsertTextFormat>,
    /// Primary range replacement edit.
    #[serde(default, rename = "textEdit", skip_serializing_if = "Option::is_none")]
    pub text_edit: Option<TextEdit>,
    /// Supplementary edits (such as auto-imports) applied on acceptance.
    #[serde(
        default,
        rename = "additionalTextEdits",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub additional_text_edits: Vec<TextEdit>,
    /// Originating server ID populated by [`MultiServerHub`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
}

/// LSP 3.18 structured snippet string value (`StringValue`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StringValue {
    /// Value kind (typically `"snippet"`).
    pub kind: String,
    /// Snippet template value.
    pub value: String,
}

/// Insert payload for an LSP 3.18 [`InlineCompletionItem`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InlineInsertText {
    /// Plain inline ghost text.
    Plain(String),
    /// Structured snippet inline text (`StringValue`).
    Snippet(StringValue),
}

impl InlineInsertText {
    /// Returns the raw text or snippet string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Plain(text) => text.as_str(),
            Self::Snippet(snippet) => snippet.value.as_str(),
        }
    }
}

/// LSP command reference invoked by code actions or inline completions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCommand {
    /// Display title of the command.
    pub title: String,
    /// Server-recognized command identifier.
    pub command: String,
    /// Optional JSON arguments passed to `workspace/executeCommand`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<serde_json::Value>,
}

/// LSP 3.18 `textDocument/inlineCompletion` ghost-text suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineCompletionItem {
    /// Text or snippet to display and insert inline.
    #[serde(rename = "insertText")]
    pub insert_text: InlineInsertText,
    /// Optional text used to filter whether the item applies as the user types.
    #[serde(
        default,
        rename = "filterText",
        skip_serializing_if = "Option::is_none"
    )]
    pub filter_text: Option<String>,
    /// Optional document range replaced by `insert_text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspRange>,
    /// Optional command executed after accepting the inline completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<LspCommand>,
}

/// Versioned batch of [`TextEdit`] operations targeting a single document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDocumentEdit {
    /// Target document URI.
    pub uri: String,
    /// Optional expected document version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i32>,
    /// Edits to apply to this document.
    pub edits: Vec<TextEdit>,
}

/// Multi-file edit bundle returned by rename, code actions, and refactorings.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkspaceEdit {
    /// Map of document URI to text edits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub changes: BTreeMap<String, Vec<TextEdit>>,
    /// Ordered versioned document edits.
    #[serde(
        default,
        rename = "documentChanges",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub document_changes: Vec<TextDocumentEdit>,
}

impl WorkspaceEdit {
    /// Returns the total number of individual [`TextEdit`] items across all documents.
    #[must_use]
    pub fn total_edits(&self) -> usize {
        let map_count: usize = self.changes.values().map(Vec::len).sum();
        let doc_count: usize = self.document_changes.iter().map(|d| d.edits.len()).sum();
        map_count + doc_count
    }
}

/// LSP code action classification string (e.g., `"quickfix"`, `"refactor.extract"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CodeActionKind(
    /// Raw LSP code action kind string.
    pub String,
);

impl CodeActionKind {
    /// Quick-fix code action (`"quickfix"`).
    #[must_use]
    pub fn quickfix() -> Self {
        Self("quickfix".to_owned())
    }

    /// Refactor code action (`"refactor"`).
    #[must_use]
    pub fn refactor() -> Self {
        Self("refactor".to_owned())
    }

    /// Organize-imports source action (`"source.organizeImports"`).
    #[must_use]
    pub fn organize_imports() -> Self {
        Self("source.organizeImports".to_owned())
    }
}

/// LSP code action representing a quick fix, refactoring, or source transformation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeAction {
    /// Short user-facing title.
    pub title: String,
    /// Optional hierarchical action kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CodeActionKind>,
    /// Diagnostics resolved by this code action.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<LspDiagnostic>,
    /// Marks this action as the preferred quick fix.
    #[serde(default, rename = "isPreferred")]
    pub is_preferred: bool,
    /// Workspace edit applied when the user accepts the action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<WorkspaceEdit>,
    /// Optional server command executed after applying `edit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<LspCommand>,
}

/// Inlay hint category (`1` = type annotation, `2` = parameter name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum InlayHintKind {
    /// Inferred type hint (`1`).
    Type = 1,
    /// Call-site parameter name hint (`2`).
    Parameter = 2,
}

impl Serialize for InlayHintKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for InlayHintKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self::Type),
            2 => Ok(Self::Parameter),
            other => Err(serde::de::Error::custom(format!(
                "invalid LSP InlayHintKind value: {other}"
            ))),
        }
    }
}

/// Clickable segment inside an [`InlayHintLabel::Parts`] label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlayHintLabelPart {
    /// Rendered text of this part.
    pub value: String,
    /// Optional hover tooltip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<MarkupOrString>,
    /// Optional jump-to-definition target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<LspLocation>,
}

/// Label representation of an [`InlayHint`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InlayHintLabel {
    /// Simple unsegmented string label.
    Simple(String),
    /// Composed clickable label parts.
    Parts(Vec<InlayHintLabelPart>),
}

impl InlayHintLabel {
    /// Renders the concatenated plain text of the hint label.
    #[must_use]
    pub fn render_text(&self) -> String {
        match self {
            Self::Simple(s) => s.clone(),
            Self::Parts(parts) => parts.iter().map(|p| p.value.as_str()).collect(),
        }
    }
}

/// Inline type or parameter annotation rendered inside a buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlayHint {
    /// Anchor position of the hint.
    pub position: LspPosition,
    /// Displayed label.
    pub label: InlayHintLabel,
    /// Optional hint classification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<InlayHintKind>,
    /// Whether to render spacing before the hint.
    #[serde(default, rename = "paddingLeft")]
    pub padding_left: bool,
    /// Whether to render spacing after the hint.
    #[serde(default, rename = "paddingRight")]
    pub padding_right: bool,
}

/// Decoded absolute LSP semantic highlighting token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SemanticToken {
    /// Zero-based line number.
    pub line: u32,
    /// Zero-based starting character offset.
    pub start_char: u32,
    /// Token length in negotiated position encoding units.
    pub length: u32,
    /// Index into the server's semantic token types legend.
    pub token_type: u32,
    /// Bitset into the server's semantic token modifiers legend.
    pub token_modifiers_bitset: u32,
}

/// Decodes LSP's delta-encoded 5-tuple semantic token array into absolute [`SemanticToken`]s.
///
/// Any trailing incomplete group (fewer than 5 integers) is ignored safely.
#[must_use]
pub fn decode_semantic_tokens(delta_data: &[u32]) -> Vec<SemanticToken> {
    let mut tokens = Vec::with_capacity(delta_data.len() / 5);
    let mut line = 0u32;
    let mut start_char = 0u32;

    for chunk in delta_data.as_chunks::<5>().0 {
        let delta_line = chunk[0];
        let delta_start = chunk[1];
        let length = chunk[2];
        let token_type = chunk[3];
        let token_modifiers_bitset = chunk[4];

        if delta_line > 0 {
            line = line.saturating_add(delta_line);
            start_char = delta_start;
        } else {
            start_char = start_char.saturating_add(delta_start);
        }

        tokens.push(SemanticToken {
            line,
            start_char,
            length,
            token_type,
            token_modifiers_bitset,
        });
    }

    tokens
}

/// Negotiated character offset encoding (LSP 3.17/3.18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PositionEncodingKind {
    /// UTF-8 code units (`"utf-8"`).
    #[serde(rename = "utf-8")]
    Utf8,
    /// UTF-16 code units (`"utf-16"`, LSP universal fallback).
    #[default]
    #[serde(rename = "utf-16")]
    Utf16,
    /// Unicode scalar values / UTF-32 code units (`"utf-32"`).
    #[serde(rename = "utf-32")]
    Utf32,
}

/// Document synchronization mode advertised by a language server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum TextDocumentSyncKind {
    /// Server does not want document sync notifications (`0`).
    None = 0,
    /// Server expects full document text on every change (`1`).
    Full = 1,
    /// Server supports incremental ranged document updates (`2`).
    #[default]
    Incremental = 2,
}

impl Serialize for TextDocumentSyncKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for TextDocumentSyncKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            0 => Ok(Self::None),
            1 => Ok(Self::Full),
            2 => Ok(Self::Incremental),
            other => Err(serde::de::Error::custom(format!(
                "invalid LSP TextDocumentSyncKind value: {other}"
            ))),
        }
    }
}

/// Normalized capability summary negotiated from an LSP `InitializeResult`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    /// Position encoding agreed upon during `initialize`.
    #[serde(default)]
    pub position_encoding: PositionEncodingKind,
    /// Text document sync strategy.
    #[serde(default)]
    pub text_document_sync: TextDocumentSyncKind,
    /// Server supports `textDocument/hover`.
    #[serde(default)]
    pub hover_provider: bool,
    /// Server supports `textDocument/completion`.
    #[serde(default)]
    pub completion_provider: bool,
    /// Server supports LSP 3.18 `textDocument/inlineCompletion`.
    #[serde(default)]
    pub inline_completion_provider: bool,
    /// Server supports `textDocument/definition`.
    #[serde(default)]
    pub definition_provider: bool,
    /// Server supports `textDocument/references`.
    #[serde(default)]
    pub references_provider: bool,
    /// Server supports `textDocument/formatting`.
    #[serde(default)]
    pub document_formatting_provider: bool,
    /// Server supports `textDocument/codeAction`.
    #[serde(default)]
    pub code_action_provider: bool,
    /// Server supports `textDocument/inlayHint`.
    #[serde(default)]
    pub inlay_hint_provider: bool,
    /// Server supports `textDocument/semanticTokens/*`.
    #[serde(default)]
    pub semantic_tokens_provider: bool,
    /// Server supports LSP 3.17 pull diagnostics (`textDocument/diagnostic`).
    #[serde(default)]
    pub diagnostic_provider: bool,
    /// Server supports `textDocument/rename`.
    #[serde(default)]
    pub rename_provider: bool,
    /// Server supports `workspace/symbol`.
    #[serde(default)]
    pub workspace_symbol_provider: bool,
}

/// Lifecycle state of an attached language server inside [`MultiServerHub`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ServerState {
    /// Server process spawned and awaiting `initialize` handshake.
    #[default]
    Starting,
    /// Server initialized and ready to handle requests.
    Ready,
    /// Server encountered recoverable errors or is restarting.
    Degraded,
    /// Server has shut down cleanly or exited.
    Stopped,
}

/// Descriptor for one language server registered with [`MultiServerHub`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachedServer {
    /// Unique identifier for this server instance (e.g., `"rust-analyzer"`, `"typos-lsp"`).
    pub id: String,
    /// Human-friendly display name.
    pub name: String,
    /// Language IDs served (use `"*"` to attach to every buffer, e.g. spell-checkers).
    pub languages: Vec<String>,
    /// Relative priority where lower numeric values win deduplication ties.
    pub priority: u16,
    /// Current lifecycle state.
    pub state: ServerState,
    /// Advertised LSP 3.17/3.18 server capabilities.
    pub capabilities: ServerCapabilities,
}

impl AttachedServer {
    /// Returns `true` if this server applies to `language_id`.
    #[must_use]
    pub fn matches_language(&self, language_id: &str) -> bool {
        self.languages
            .iter()
            .any(|lang| lang == "*" || lang.eq_ignore_ascii_case(language_id))
    }
}

/// Multi-server LSP multiplexer attaching multiple servers per language/buffer and
/// cleanly merging and deduplicating diagnostics, completions, and inline completions.
#[derive(Debug)]
pub struct MultiServerHub {
    servers: HashMap<String, AttachedServer>,
    buffer_attachments: HashMap<String, Vec<String>>,
    /// Per-URI, per-server diagnostic store.
    diagnostics: HashMap<String, HashMap<String, Vec<LspDiagnostic>>>,
    next_id: i64,
}

impl Default for MultiServerHub {
    fn default() -> Self {
        Self::new()
    }
}

impl MultiServerHub {
    /// Creates an empty [`MultiServerHub`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            servers: HashMap::new(),
            buffer_attachments: HashMap::new(),
            diagnostics: HashMap::new(),
            next_id: 1,
        }
    }

    /// Allocates the next monotonic JSON-RPC request identifier.
    pub fn next_request_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Registers or updates a language server descriptor.
    pub fn register_server(&mut self, server: AttachedServer) {
        self.servers.insert(server.id.clone(), server);
    }

    /// Unregisters a language server and clears its cached buffer attachments and diagnostics.
    pub fn unregister_server(&mut self, server_id: &str) -> bool {
        let removed = self.servers.remove(server_id).is_some();
        if removed {
            for attached in self.buffer_attachments.values_mut() {
                attached.retain(|id| id != server_id);
            }
            for per_server in self.diagnostics.values_mut() {
                per_server.remove(server_id);
            }
        }
        removed
    }

    /// Updates the lifecycle state of a registered server.
    pub fn set_server_state(&mut self, server_id: &str, state: ServerState) -> bool {
        if let Some(server) = self.servers.get_mut(server_id) {
            server.state = state;
            true
        } else {
            false
        }
    }

    /// Returns all registered servers applicable to `language_id`, sorted by priority.
    #[must_use]
    pub fn servers_for_language(&self, language_id: &str) -> Vec<&AttachedServer> {
        let mut matched: Vec<&AttachedServer> = self
            .servers
            .values()
            .filter(|s| s.state != ServerState::Stopped && s.matches_language(language_id))
            .collect();
        matched.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
        matched
    }

    /// Attaches all matching non-stopped servers to `uri` for `language_id` and returns their IDs.
    pub fn attach_buffer(&mut self, uri: impl Into<String>, language_id: &str) -> Vec<String> {
        let uri = uri.into();
        let ids: Vec<String> = self
            .servers_for_language(language_id)
            .into_iter()
            .map(|s| s.id.clone())
            .collect();
        self.buffer_attachments.insert(uri, ids.clone());
        ids
    }

    /// Detaches all servers from `uri` and drops its cached diagnostics.
    pub fn detach_buffer(&mut self, uri: &str) {
        self.buffer_attachments.remove(uri);
        self.diagnostics.remove(uri);
    }

    /// Returns the non-stopped servers currently attached to `uri`, ordered by priority.
    #[must_use]
    pub fn servers_for_buffer(&self, uri: &str) -> Vec<&AttachedServer> {
        let Some(ids) = self.buffer_attachments.get(uri) else {
            return Vec::new();
        };
        let mut list: Vec<&AttachedServer> = ids
            .iter()
            .filter_map(|id| self.servers.get(id))
            .filter(|s| s.state != ServerState::Stopped)
            .collect();
        list.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// Stores the latest published diagnostics from `server_id` for document `uri`.
    pub fn publish_diagnostics(
        &mut self,
        server_id: &str,
        uri: impl Into<String>,
        mut diagnostics: Vec<LspDiagnostic>,
    ) {
        for diag in &mut diagnostics {
            if diag.server_id.is_none() {
                diag.server_id = Some(server_id.to_owned());
            }
        }
        self.diagnostics
            .entry(uri.into())
            .or_default()
            .insert(server_id.to_owned(), diagnostics);
    }

    /// Merges and deduplicates diagnostics across all servers reporting on `uri`.
    ///
    /// Duplicates sharing `(range, severity, normalized_message)` collapse to a single entry,
    /// retaining the version from the higher-priority server (or preferring structured
    /// [`MarkupContent`] / coded diagnostics on equal priority). Results are sorted by
    /// `(range.start, range.end, severity, message)`.
    #[must_use]
    pub fn merged_diagnostics(&self, uri: &str) -> Vec<LspDiagnostic> {
        let Some(per_server) = self.diagnostics.get(uri) else {
            return Vec::new();
        };

        // Order server inputs by server priority so higher-priority servers are evaluated first.
        let mut server_entries: Vec<(&String, &Vec<LspDiagnostic>)> = per_server.iter().collect();
        server_entries.sort_by(|(a_id, _), (b_id, _)| {
            self.server_priority(a_id)
                .cmp(&self.server_priority(b_id))
                .then_with(|| a_id.cmp(b_id))
        });

        let mut dedup: HashMap<(LspRange, Option<DiagnosticSeverity>, String), LspDiagnostic> =
            HashMap::new();

        for (_, diags) in server_entries {
            for diag in diags {
                let key = (
                    diag.range,
                    diag.severity,
                    normalize_diagnostic_message(diag.message.as_str()),
                );
                match dedup.get_mut(&key) {
                    None => {
                        dedup.insert(key, diag.clone());
                    }
                    Some(existing) => {
                        // Upgrade if the incoming duplicate carries strictly richer metadata
                        // (e.g., LSP 3.18 MarkupContent or a diagnostic code when existing lacks it)
                        // while having at least equal server priority.
                        let existing_prio = existing
                            .server_id
                            .as_deref()
                            .map_or(u16::MAX, |id| self.server_priority(id));
                        let incoming_prio = diag
                            .server_id
                            .as_deref()
                            .map_or(u16::MAX, |id| self.server_priority(id));
                        if incoming_prio <= existing_prio && is_richer_diagnostic(diag, existing) {
                            *existing = diag.clone();
                        }
                    }
                }
            }
        }

        let mut merged: Vec<LspDiagnostic> = dedup.into_values().collect();
        merged.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then_with(|| a.range.end.cmp(&b.range.end))
                .then_with(|| {
                    a.severity
                        .unwrap_or(DiagnosticSeverity::Error)
                        .cmp(&b.severity.unwrap_or(DiagnosticSeverity::Error))
                })
                .then_with(|| a.message.as_str().cmp(b.message.as_str()))
        });
        merged
    }

    /// Merges and deduplicates completion items returned by multiple servers.
    ///
    /// Deduplication keys on `(label, kind, effective_insert_text)` and prefers the
    /// higher-priority server (or richer detail/documentation on ties).
    #[must_use]
    pub fn merge_completions(
        &self,
        mut responses: Vec<(String, Vec<CompletionItem>)>,
    ) -> Vec<CompletionItem> {
        responses.sort_by(|(a_id, _), (b_id, _)| {
            self.server_priority(a_id)
                .cmp(&self.server_priority(b_id))
                .then_with(|| a_id.cmp(b_id))
        });

        let mut dedup: HashMap<
            (String, Option<CompletionItemKind>, String),
            (u16, CompletionItem),
        > = HashMap::new();

        for (server_id, items) in responses {
            let prio = self.server_priority(&server_id);
            for mut item in items {
                item.server_id = Some(server_id.clone());
                let effective_insert = item
                    .insert_text
                    .clone()
                    .unwrap_or_else(|| item.label.clone());
                let key = (item.label.clone(), item.kind, effective_insert);

                match dedup.get_mut(&key) {
                    None => {
                        dedup.insert(key, (prio, item));
                    }
                    Some((existing_prio, existing_item)) => {
                        let incoming_richer = (item.documentation.is_some()
                            && existing_item.documentation.is_none())
                            || (item.detail.is_some() && existing_item.detail.is_none());
                        if prio < *existing_prio || (prio == *existing_prio && incoming_richer) {
                            *existing_prio = prio;
                            *existing_item = item;
                        }
                    }
                }
            }
        }

        let mut merged: Vec<(u16, CompletionItem)> = dedup.into_values().collect();
        merged.sort_by(|(a_prio, a), (b_prio, b)| {
            let a_sort = a.sort_text.as_deref().unwrap_or(a.label.as_str());
            let b_sort = b.sort_text.as_deref().unwrap_or(b.label.as_str());
            a_sort
                .cmp(b_sort)
                .then_with(|| a_prio.cmp(b_prio))
                .then_with(|| a.label.cmp(&b.label))
        });

        merged.into_iter().map(|(_, item)| item).collect()
    }

    /// Merges and deduplicates LSP 3.18 inline completions from multiple providers.
    #[must_use]
    pub fn merge_inline_completions(
        &self,
        mut responses: Vec<(String, Vec<InlineCompletionItem>)>,
    ) -> Vec<InlineCompletionItem> {
        responses.sort_by(|(a_id, _), (b_id, _)| {
            self.server_priority(a_id)
                .cmp(&self.server_priority(b_id))
                .then_with(|| a_id.cmp(b_id))
        });

        let mut seen = std::collections::HashSet::new();
        let mut merged = Vec::new();
        for (_, items) in responses {
            for item in items {
                let key = (item.range, item.insert_text.as_str().to_owned());
                if seen.insert(key) {
                    merged.push(item);
                }
            }
        }
        merged
    }

    fn server_priority(&self, server_id: &str) -> u16 {
        self.servers
            .get(server_id)
            .map_or(u16::MAX, |server| server.priority)
    }
}

fn normalize_diagnostic_message(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn is_richer_diagnostic(candidate: &LspDiagnostic, existing: &LspDiagnostic) -> bool {
    let candidate_score = usize::from(candidate.message.is_markup())
        + usize::from(candidate.code.is_some())
        + usize::from(!candidate.related_information.is_empty());
    let existing_score = usize::from(existing.message.is_markup())
        + usize::from(existing.code.is_some())
        + usize::from(!existing.related_information.is_empty());
    candidate_score > existing_score
}
