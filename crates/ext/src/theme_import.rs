//! JSONC-tolerant Color Theme importer mapping `colors.*`,
//! `tokenColors`, and `semanticTokenColors` into Ecclesia's Theme IR.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Broad appearance classification of an imported theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeKind {
    /// Standard dark color scheme.
    #[default]
    Dark,
    /// Standard light color scheme.
    Light,
    /// High-contrast dark color scheme (`hc` / `hc-black`).
    HighContrastDark,
    /// High-contrast light color scheme (`hcLight` / `hc-light`).
    HighContrastLight,
}

/// 8-bit sRGBA color value normalized from hex notation (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RgbaColor {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`, where `255` is fully opaque).
    pub a: u8,
}

impl RgbaColor {
    /// Creates a new sRGBA color.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parses a CSS/JSONC hexadecimal color string (`#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA`).
    #[must_use]
    pub fn parse_hex(raw: &str) -> Option<Self> {
        let hex = raw.trim().strip_prefix('#')?;
        if !hex.is_ascii() {
            return None;
        }
        match hex.len() {
            3 => {
                let r = parse_nibble(hex.as_bytes()[0])? * 17;
                let g = parse_nibble(hex.as_bytes()[1])? * 17;
                let b = parse_nibble(hex.as_bytes()[2])? * 17;
                Some(Self::new(r, g, b, 255))
            }
            4 => {
                let r = parse_nibble(hex.as_bytes()[0])? * 17;
                let g = parse_nibble(hex.as_bytes()[1])? * 17;
                let b = parse_nibble(hex.as_bytes()[2])? * 17;
                let a = parse_nibble(hex.as_bytes()[3])? * 17;
                Some(Self::new(r, g, b, a))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Self::new(r, g, b, 255))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Self::new(r, g, b, a))
            }
            _ => None,
        }
    }

    /// Formats the color as `#rrggbb` when opaque or `#rrggbbaa` when translucent.
    #[must_use]
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// Computes WCAG 2.x relative luminance in `0.0..=1.0`.
    #[must_use]
    pub fn relative_luminance(self) -> f64 {
        let to_linear = |channel: u8| -> f64 {
            let s = f64::from(channel) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * to_linear(self.r) + 0.7152 * to_linear(self.g) + 0.0722 * to_linear(self.b)
    }

    /// Returns `true` when this color's luminance places it in the dark surface range.
    #[must_use]
    pub fn is_dark(self) -> bool {
        self.relative_luminance() < 0.179
    }
}

impl fmt::Display for RgbaColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

fn parse_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Semantic UI surface and shell tokens mapped from JSONC color theme `colors.*`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UiThemeTokens {
    /// Primary editor viewport background (`editor.background`).
    pub editor_background: Option<RgbaColor>,
    /// Primary editor text foreground (`editor.foreground`).
    pub editor_foreground: Option<RgbaColor>,
    /// Selected text highlight (`editor.selectionBackground`).
    pub editor_selection: Option<RgbaColor>,
    /// Active line highlight (`editor.lineHighlightBackground`).
    pub editor_line_highlight: Option<RgbaColor>,
    /// Caret / cursor foreground (`editorCursor.foreground`).
    pub editor_cursor: Option<RgbaColor>,
    /// Editor gutter background (`editorGutter.background`).
    pub editor_gutter_background: Option<RgbaColor>,
    /// Inactive line number color (`editorLineNumber.foreground`).
    pub editor_line_number: Option<RgbaColor>,
    /// Active line number color (`editorLineNumber.activeForeground`).
    pub editor_line_number_active: Option<RgbaColor>,
    /// Sidebar background (`sideBar.background`).
    pub sidebar_background: Option<RgbaColor>,
    /// Sidebar foreground (`sideBar.foreground`).
    pub sidebar_foreground: Option<RgbaColor>,
    /// Sidebar border (`sideBar.border`).
    pub sidebar_border: Option<RgbaColor>,
    /// Activity bar / icon rail background (`activityBar.background`).
    pub activity_bar_background: Option<RgbaColor>,
    /// Active tab surface (`tab.activeBackground`).
    pub tab_active_background: Option<RgbaColor>,
    /// Active tab label (`tab.activeForeground`).
    pub tab_active_foreground: Option<RgbaColor>,
    /// Inactive tab surface (`tab.inactiveBackground`).
    pub tab_inactive_background: Option<RgbaColor>,
    /// Inactive tab label (`tab.inactiveForeground`).
    pub tab_inactive_foreground: Option<RgbaColor>,
    /// Tab strip container background (`editorGroupHeader.tabsBackground`).
    pub tab_bar_background: Option<RgbaColor>,
    /// Bottom status bar background (`statusBar.background`).
    pub status_bar_background: Option<RgbaColor>,
    /// Bottom status bar foreground (`statusBar.foreground`).
    pub status_bar_foreground: Option<RgbaColor>,
    /// Keyboard focus ring color (`focusBorder`).
    pub focus_border: Option<RgbaColor>,
    /// Bottom panel / terminal drawer background (`panel.background`).
    pub panel_background: Option<RgbaColor>,
    /// Bottom panel border (`panel.border`).
    pub panel_border: Option<RgbaColor>,
    /// Title bar active background (`titleBar.activeBackground`).
    pub title_bar_background: Option<RgbaColor>,
    /// Title bar active foreground (`titleBar.activeForeground`).
    pub title_bar_foreground: Option<RgbaColor>,
    /// Text input background (`input.background`).
    pub input_background: Option<RgbaColor>,
    /// Text input foreground (`input.foreground`).
    pub input_foreground: Option<RgbaColor>,
    /// Text input border (`input.border`).
    pub input_border: Option<RgbaColor>,
    /// Primary button background (`button.background`).
    pub button_background: Option<RgbaColor>,
    /// Primary button foreground (`button.foreground`).
    pub button_foreground: Option<RgbaColor>,
    /// Active list row selection background (`list.activeSelectionBackground`).
    pub list_active_background: Option<RgbaColor>,
    /// Hovered list row background (`list.hoverBackground`).
    pub list_hover_background: Option<RgbaColor>,
    /// Error diagnostic foreground (`editorError.foreground` or `errorForeground`).
    pub error_foreground: Option<RgbaColor>,
    /// Warning diagnostic foreground (`editorWarning.foreground`).
    pub warning_foreground: Option<RgbaColor>,
    /// Info diagnostic foreground (`editorInfo.foreground`).
    pub info_foreground: Option<RgbaColor>,
    /// Additional valid JSONC theme color keys preserved verbatim for downstream consumers.
    pub extra_colors: BTreeMap<String, RgbaColor>,
}

/// TextMate / semantic token font decoration flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct TokenFontStyle {
    /// Bold weight enabled.
    pub bold: bool,
    /// Italic slant enabled.
    pub italic: bool,
    /// Underline decoration enabled.
    pub underline: bool,
    /// Strikethrough decoration enabled.
    pub strikethrough: bool,
}

impl TokenFontStyle {
    /// Parses a color theme `fontStyle` space-delimited string such as `"bold italic"`.
    #[must_use]
    pub fn parse_str(raw: &str) -> Self {
        let mut style = Self::default();
        for token in raw.split_whitespace() {
            if token.eq_ignore_ascii_case("bold") {
                style.bold = true;
            } else if token.eq_ignore_ascii_case("italic") {
                style.italic = true;
            } else if token.eq_ignore_ascii_case("underline") {
                style.underline = true;
            } else if token.eq_ignore_ascii_case("strikethrough") {
                style.strikethrough = true;
            }
        }
        style
    }
}

/// One TextMate `tokenColors` rule imported from a JSONC Color Theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenColorRule {
    /// Optional human-readable rule name.
    pub name: Option<String>,
    /// TextMate scopes matched by this rule (empty denotes global default settings).
    pub scopes: Vec<String>,
    /// Optional foreground text color.
    pub foreground: Option<RgbaColor>,
    /// Optional background highlight color.
    pub background: Option<RgbaColor>,
    /// Optional font style flags.
    pub font_style: Option<TokenFontStyle>,
}

/// One LSP semantic token color entry imported from `semanticTokenColors`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticTokenStyle {
    /// Optional foreground color.
    pub foreground: Option<RgbaColor>,
    /// Optional font style flags.
    pub font_style: Option<TokenFontStyle>,
}

/// Complete Ecclesia Theme IR imported from a JSONC Color Theme file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedTheme {
    /// Display name of the imported theme.
    pub name: String,
    /// Appearance classification (`Dark`, `Light`, `HighContrastDark`, `HighContrastLight`).
    pub kind: ThemeKind,
    /// Whether the source theme enables LSP semantic highlighting.
    pub semantic_highlighting: bool,
    /// Mapped semantic UI chrome and surface tokens.
    pub ui: UiThemeTokens,
    /// Ordered TextMate `tokenColors` rules.
    pub token_colors: Vec<TokenColorRule>,
    /// Sorted map of LSP `semanticTokenColors` selectors to styles.
    pub semantic_token_colors: BTreeMap<String, SemanticTokenStyle>,
}

/// Errors produced while importing a JSONC Color Theme.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ThemeImportError {
    /// The JSONC input could not be parsed as valid JSON after comment/trailing-comma stripping.
    #[error("failed to parse JSONC Color Theme: {0}")]
    JsonParse(String),
    /// The root JSON value was not an object.
    #[error("Color Theme root must be a JSON object")]
    InvalidRoot,
}

/// Strips UTF-8 BOM, `//` and `/* */` comments, and trailing commas from JSONC text.
#[must_use]
pub(crate) fn strip_jsonc(input: &str) -> String {
    let source = input.strip_prefix('\u{feff}').unwrap_or(input);
    let no_comments = strip_jsonc_comments(source);
    strip_trailing_commas(&no_comments)
}

fn strip_jsonc_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;

    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }

        if ch == '/' {
            match chars.peek().copied() {
                Some('/') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if c == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                    continue;
                }
                Some('*') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\n' {
                            out.push('\n');
                        } else if c == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }

        out.push(ch);
    }

    out
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b',' {
            let mut look = i + 1;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < bytes.len() && (bytes[look] == b'}' || bytes[look] == b']') {
                i += 1;
                continue;
            }
            out.push(',');
            i += 1;
            continue;
        }

        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Imports a JSONC Color Theme file into Ecclesia's [`ImportedTheme`] IR.
///
/// Tolerates `//` line comments, `/* */` block comments, and trailing commas commonly
/// present in JSONC color theme files.
///
/// # Errors
///
/// Returns [`ThemeImportError::JsonParse`] on malformed JSON or [`ThemeImportError::InvalidRoot`]
/// when the top-level value is not an object.
pub fn import_theme_json(jsonc: &str) -> Result<ImportedTheme, ThemeImportError> {
    let clean = strip_jsonc(jsonc);
    let root: Value =
        serde_json::from_str(&clean).map_err(|err| ThemeImportError::JsonParse(err.to_string()))?;
    let Some(obj) = root.as_object() else {
        return Err(ThemeImportError::InvalidRoot);
    };

    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Color Theme")
        .to_owned();

    let semantic_highlighting = obj
        .get("semanticHighlighting")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let ui = obj
        .get("colors")
        .and_then(Value::as_object)
        .map(parse_ui_colors)
        .unwrap_or_default();

    let kind = infer_theme_kind(obj.get("type").and_then(Value::as_str), &ui);

    let token_colors = obj
        .get("tokenColors")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_token_color_rule).collect())
        .unwrap_or_default();

    let semantic_token_colors = obj
        .get("semanticTokenColors")
        .and_then(Value::as_object)
        .map(parse_semantic_token_colors)
        .unwrap_or_default();

    Ok(ImportedTheme {
        name,
        kind,
        semantic_highlighting,
        ui,
        token_colors,
        semantic_token_colors,
    })
}

fn infer_theme_kind(raw_type: Option<&str>, ui: &UiThemeTokens) -> ThemeKind {
    if let Some(kind_str) = raw_type {
        let lower = kind_str.trim().to_ascii_lowercase();
        match lower.as_str() {
            "light" | "vs" => return ThemeKind::Light,
            "dark" | "vs-dark" => return ThemeKind::Dark,
            "hc" | "hc-black" | "hcdark" | "high-contrast-dark" => {
                return ThemeKind::HighContrastDark;
            }
            "hclight" | "hc-light" | "high-contrast-light" => {
                return ThemeKind::HighContrastLight;
            }
            _ => {}
        }
    }

    match ui.editor_background {
        Some(bg) if !bg.is_dark() => ThemeKind::Light,
        _ => ThemeKind::Dark,
    }
}

fn parse_ui_colors(map: &serde_json::Map<String, Value>) -> UiThemeTokens {
    let mut ui = UiThemeTokens::default();

    for (key, value) in map {
        let Some(hex_str) = value.as_str() else {
            continue;
        };
        let Some(color) = RgbaColor::parse_hex(hex_str) else {
            continue;
        };

        match key.as_str() {
            "editor.background" => ui.editor_background = Some(color),
            "editor.foreground" => ui.editor_foreground = Some(color),
            "editor.selectionBackground" => ui.editor_selection = Some(color),
            "editor.lineHighlightBackground" => ui.editor_line_highlight = Some(color),
            "editorCursor.foreground" => ui.editor_cursor = Some(color),
            "editorGutter.background" => ui.editor_gutter_background = Some(color),
            "editorLineNumber.foreground" => ui.editor_line_number = Some(color),
            "editorLineNumber.activeForeground" => ui.editor_line_number_active = Some(color),
            "sideBar.background" => ui.sidebar_background = Some(color),
            "sideBar.foreground" => ui.sidebar_foreground = Some(color),
            "sideBar.border" => ui.sidebar_border = Some(color),
            "activityBar.background" => ui.activity_bar_background = Some(color),
            "tab.activeBackground" => ui.tab_active_background = Some(color),
            "tab.activeForeground" => ui.tab_active_foreground = Some(color),
            "tab.inactiveBackground" => ui.tab_inactive_background = Some(color),
            "tab.inactiveForeground" => ui.tab_inactive_foreground = Some(color),
            "editorGroupHeader.tabsBackground" => ui.tab_bar_background = Some(color),
            "statusBar.background" => ui.status_bar_background = Some(color),
            "statusBar.foreground" => ui.status_bar_foreground = Some(color),
            "focusBorder" => ui.focus_border = Some(color),
            "panel.background" => ui.panel_background = Some(color),
            "panel.border" => ui.panel_border = Some(color),
            "titleBar.activeBackground" => ui.title_bar_background = Some(color),
            "titleBar.activeForeground" => ui.title_bar_foreground = Some(color),
            "input.background" => ui.input_background = Some(color),
            "input.foreground" => ui.input_foreground = Some(color),
            "input.border" => ui.input_border = Some(color),
            "button.background" => ui.button_background = Some(color),
            "button.foreground" => ui.button_foreground = Some(color),
            "list.activeSelectionBackground" => ui.list_active_background = Some(color),
            "list.hoverBackground" => ui.list_hover_background = Some(color),
            "editorError.foreground" => ui.error_foreground = Some(color),
            "errorForeground" => {
                if ui.error_foreground.is_none() {
                    ui.error_foreground = Some(color);
                }
            }
            "editorWarning.foreground" => ui.warning_foreground = Some(color),
            "editorInfo.foreground" => ui.info_foreground = Some(color),
            _ => {
                ui.extra_colors.insert(key.clone(), color);
            }
        }
    }

    ui
}

fn parse_token_color_rule(value: &Value) -> Option<TokenColorRule> {
    let obj = value.as_object()?;
    let settings = obj.get("settings").and_then(Value::as_object)?;

    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);

    let scopes = match obj.get("scope") {
        Some(Value::String(s)) => s
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        _ => Vec::new(),
    };

    let foreground = settings
        .get("foreground")
        .and_then(Value::as_str)
        .and_then(RgbaColor::parse_hex);
    let background = settings
        .get("background")
        .and_then(Value::as_str)
        .and_then(RgbaColor::parse_hex);
    let font_style = settings
        .get("fontStyle")
        .and_then(Value::as_str)
        .map(TokenFontStyle::parse_str);

    Some(TokenColorRule {
        name,
        scopes,
        foreground,
        background,
        font_style,
    })
}

fn parse_semantic_token_colors(
    map: &serde_json::Map<String, Value>,
) -> BTreeMap<String, SemanticTokenStyle> {
    let mut out = BTreeMap::new();

    for (selector, value) in map {
        let style = match value {
            Value::String(hex) => RgbaColor::parse_hex(hex).map(|fg| SemanticTokenStyle {
                foreground: Some(fg),
                font_style: None,
            }),
            Value::Object(obj) => {
                let foreground = obj
                    .get("foreground")
                    .and_then(Value::as_str)
                    .and_then(RgbaColor::parse_hex);

                let mut font_style = obj
                    .get("fontStyle")
                    .and_then(Value::as_str)
                    .map(TokenFontStyle::parse_str);

                let has_explicit_flag = obj.contains_key("bold")
                    || obj.contains_key("italic")
                    || obj.contains_key("underline")
                    || obj.contains_key("strikethrough");

                if has_explicit_flag {
                    let mut flags = font_style.unwrap_or_default();
                    if let Some(v) = obj.get("bold").and_then(Value::as_bool) {
                        flags.bold = v;
                    }
                    if let Some(v) = obj.get("italic").and_then(Value::as_bool) {
                        flags.italic = v;
                    }
                    if let Some(v) = obj.get("underline").and_then(Value::as_bool) {
                        flags.underline = v;
                    }
                    if let Some(v) = obj.get("strikethrough").and_then(Value::as_bool) {
                        flags.strikethrough = v;
                    }
                    font_style = Some(flags);
                }

                if foreground.is_some() || font_style.is_some() {
                    Some(SemanticTokenStyle {
                        foreground,
                        font_style,
                    })
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some(parsed) = style {
            out.insert(selector.clone(), parsed);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_jsonc_color_theme_with_comments_and_trailing_commas() {
        let jsonc = r##"{
            // One Dark style theme
            "name": "Ecclesia Midnight",
            "type": "dark",
            "semanticHighlighting": true,
            /* Surface & chrome colors */
            "colors": {
                "editor.background": "#1e222a",
                "editor.foreground": "#abb2bf",
                "sideBar.background": "#181b22",
                "tab.activeBackground": "#282c34",
                "focusBorder": "#528bffcc",
                "statusBar.background": "#21252b",
                "custom.extra": "#fff",
            },
            "tokenColors": [
                {
                    "name": "Comments",
                    "scope": "comment, punctuation.definition.comment",
                    "settings": {
                        "foreground": "#5c6370",
                        "fontStyle": "italic",
                    },
                },
                {
                    "name": "Keywords",
                    "scope": ["keyword.control", "storage.type"],
                    "settings": {
                        "foreground": "#c678dd",
                        "fontStyle": "bold",
                    },
                },
            ],
            "semanticTokenColors": {
                "function": "#61afef",
                "variable.readonly": {
                    "foreground": "#e06c75",
                    "bold": true,
                    "underline": true,
                },
            },
        }"##;

        let theme = import_theme_json(jsonc).unwrap();
        assert_eq!(theme.name, "Ecclesia Midnight");
        assert_eq!(theme.kind, ThemeKind::Dark);
        assert!(theme.semantic_highlighting);
        assert_eq!(
            theme.ui.editor_background,
            Some(RgbaColor::new(0x1e, 0x22, 0x2a, 0xff))
        );
        assert_eq!(
            theme.ui.focus_border,
            Some(RgbaColor::new(0x52, 0x8b, 0xff, 0xcc))
        );
        assert_eq!(
            theme.ui.extra_colors.get("custom.extra"),
            Some(&RgbaColor::new(0xff, 0xff, 0xff, 0xff))
        );
        assert_eq!(theme.token_colors.len(), 2);
        assert_eq!(
            theme.token_colors[0].scopes,
            vec!["comment", "punctuation.definition.comment"]
        );
        assert_eq!(
            theme.token_colors[0].font_style,
            Some(TokenFontStyle {
                italic: true,
                ..TokenFontStyle::default()
            })
        );
        assert_eq!(
            theme.semantic_token_colors["function"].foreground,
            Some(RgbaColor::new(0x61, 0xaf, 0xef, 0xff))
        );
        assert_eq!(
            theme.semantic_token_colors["variable.readonly"].font_style,
            Some(TokenFontStyle {
                bold: true,
                underline: true,
                ..TokenFontStyle::default()
            })
        );
    }

    #[test]
    fn infers_light_theme_from_editor_background_when_type_missing() {
        let json = r##"{
            "name": "Paper",
            "colors": { "editor.background": "#fafafa", "editor.foreground": "#222" }
        }"##;
        let theme = import_theme_json(json).unwrap();
        assert_eq!(theme.kind, ThemeKind::Light);
    }

    #[test]
    fn preserves_url_slashes_inside_jsonc_strings() {
        let jsonc = r##"{
            "name": "https://example.com // not a comment",
            "colors": { "editor.background": "#101010", }
        }"##;
        let theme = import_theme_json(jsonc).unwrap();
        assert_eq!(theme.name, "https://example.com // not a comment");
    }

    #[test]
    fn parse_hex_rejects_non_ascii_without_panicking() {
        assert_eq!(RgbaColor::parse_hex("#中中"), None);
        assert_eq!(RgbaColor::parse_hex("#ééé"), None);
        assert_eq!(RgbaColor::parse_hex("#中中中"), None);
    }
}
