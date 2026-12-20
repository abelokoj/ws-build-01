#![forbid(unsafe_code)]
//! Crisp, color-coded `48x48` pure-vector filetype SVG icons for opened file tabs, the Explorer
//! file tree, and the Tab List dropdown.
//!
//! Designed in the same Adobe Acrobat 2026 Model pastel-duotone visual language as
//! [`crate::icons`] and [`crate::rail_icons`], with optical `~82%` ink fill (`x=6..42, y=4..44`),
//! automatic Light/Dark mode contrast adaptation, and `OnceLock` cached data URIs for zero
//! per-frame allocations across Windows, macOS, and Linux.

use std::sync::OnceLock;

use nsh_core::prelude::*;

/// Recognizable filetype category determining the vector badge rendered beside each file tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum FileTypeIcon {
    /// Typst documents (`.typ`).
    Typst = 0,
    /// Markdown documents (`.md`, `.markdown`, `.mdx`).
    Markdown = 1,
    /// Plain text & logs (`.txt`, `.log`, `.rtf`, `.org`, `.rst`, `.adoc`).
    PlainText = 2,
    /// Persistent Buffer Notes.
    Note = 3,
    /// Rust source (`.rs`).
    Rust = 4,
    /// Python scripts (`.py`, `.pyi`, `.pyw`).
    Python = 5,
    /// JavaScript (`.js`, `.mjs`, `.cjs`, `.jsx`).
    JavaScript = 6,
    /// TypeScript (`.ts`, `.mts`, `.cts`, `.tsx`).
    TypeScript = 7,
    /// HTML / XML / SVG markup.
    Html = 8,
    /// CSS / SCSS / Less stylesheets.
    Css = 9,
    /// JSON / JSONC data files.
    Json = 10,
    /// TOML / YAML / INI / env configuration files.
    Config = 11,
    /// BibTeX / CSL bibliography files (`.bib`, `.csl`, `.ris`).
    BibTex = 12,
    /// LaTeX / TeX documents (`.tex`, `.sty`, `.cls`).
    Latex = 13,
    /// PDF documents (`.pdf`).
    Pdf = 14,
    /// CSV / TSV / tabular spreadsheets.
    Spreadsheet = 15,
    /// Shell & PowerShell scripts (`.sh`, `.ps1`, `.bat`, `.cmd`).
    Shell = 16,
    /// Compiled & general programming languages (`.c`, `.cpp`, `.go`, `.java`, `.cs`, `.zig`, etc.).
    Code = 17,
    /// Raster images (`.png`, `.jpg`, `.webp`, `.gif`, etc.).
    Image = 18,
    /// SQL & database files (`.sql`, `.sqlite`, `.db`).
    Database = 19,
    /// Fallback document sheet for unrecognized extensions.
    #[default]
    Generic = 20,
}

impl FileTypeIcon {
    /// Total number of [`FileTypeIcon`] variants.
    pub const COUNT: usize = 21;

    /// All variants in deterministic enum order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Typst,
        Self::Markdown,
        Self::PlainText,
        Self::Note,
        Self::Rust,
        Self::Python,
        Self::JavaScript,
        Self::TypeScript,
        Self::Html,
        Self::Css,
        Self::Json,
        Self::Config,
        Self::BibTex,
        Self::Latex,
        Self::Pdf,
        Self::Spreadsheet,
        Self::Shell,
        Self::Code,
        Self::Image,
        Self::Database,
        Self::Generic,
    ];

    /// Zero-based dense table index for static cache lookups.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Resolves a [`FileTypeIcon`] from a filename or path string (case-insensitive extension match).
    #[must_use]
    pub fn from_filename(name: &str) -> Self {
        let trimmed = name.trim();
        let base = trimmed
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(trimmed)
            .to_ascii_lowercase();

        if base == "cargo.lock"
            || base == ".gitignore"
            || base == ".env"
            || base.starts_with(".env.")
        {
            return Self::Config;
        }
        if base == "makefile" || base == "justfile" || base == "dockerfile" {
            return Self::Shell;
        }

        let Some((_, ext)) = base.rsplit_once('.') else {
            return Self::PlainText;
        };
        Self::from_extension(ext)
    }

    /// Resolves a [`FileTypeIcon`] from a lowercase or mixed-case file extension without leading dot.
    #[must_use]
    pub fn from_extension(ext: &str) -> Self {
        match ext
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "typ" | "typst" => Self::Typst,
            "md" | "markdown" | "mdx" | "mkd" => Self::Markdown,
            "txt" | "text" | "log" | "rtf" | "org" | "rst" | "adoc" | "asciidoc" => Self::PlainText,
            "rs" => Self::Rust,
            "py" | "pyi" | "pyw" | "ipynb" => Self::Python,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "ts" | "mts" | "cts" | "tsx" => Self::TypeScript,
            "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "svelte" => Self::Html,
            "css" | "scss" | "sass" | "less" => Self::Css,
            "json" | "jsonc" | "json5" | "jsonl" => Self::Json,
            "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "env" | "lock" | "properties" => {
                Self::Config
            }
            "bib" | "bibtex" | "csl" | "ris" => Self::BibTex,
            "tex" | "latex" | "sty" | "cls" | "ltx" | "dtx" => Self::Latex,
            "pdf" => Self::Pdf,
            "csv" | "tsv" | "xlsx" | "xls" | "ods" => Self::Spreadsheet,
            "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "bat" | "cmd" => Self::Shell,
            "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "go" | "java" | "cs" | "zig"
            | "swift" | "kt" | "kts" | "rb" | "php" | "lua" | "r" | "jl" | "dart" | "scala"
            | "hs" | "ex" | "exs" | "nim" | "v" => Self::Code,
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "avif" | "tif" | "tiff" => {
                Self::Image
            }
            "sql" | "sqlite" | "sqlite3" | "db" => Self::Database,
            _ => Self::Generic,
        }
    }

    /// Short human-readable filetype label for accessibility descriptions and tests.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Typst => "Typst",
            Self::Markdown => "Markdown",
            Self::PlainText => "Text",
            Self::Note => "Note",
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Html => "HTML/XML",
            Self::Css => "CSS",
            Self::Json => "JSON",
            Self::Config => "Config",
            Self::BibTex => "BibTeX",
            Self::Latex => "LaTeX",
            Self::Pdf => "PDF",
            Self::Spreadsheet => "CSV/Table",
            Self::Shell => "Shell",
            Self::Code => "Code",
            Self::Image => "Image",
            Self::Database => "SQL",
            Self::Generic => "File",
        }
    }

    /// Returns `(stroke_hex, fill_opacity)` tailored for crisp contrast in Light and Dark modes.
    #[must_use]
    const fn palette(self, dark_mode: bool) -> (&'static str, &'static str) {
        match (self, dark_mode) {
            (Self::Typst, false) => ("#0F7C76", "0.22"),
            (Self::Typst, true) => ("#36D4CB", "0.26"),
            (Self::Markdown, false) => ("#1B66C9", "0.21"),
            (Self::Markdown, true) => ("#5EA8FF", "0.26"),
            (Self::PlainText, false) => ("#4F647E", "0.20"),
            (Self::PlainText, true) => ("#9EB5D1", "0.24"),
            (Self::Note, false) => ("#7C42DB", "0.21"),
            (Self::Note, true) => ("#B589FF", "0.26"),
            (Self::Rust, false) => ("#B84B0E", "0.22"),
            (Self::Rust, true) => ("#FF8C4B", "0.26"),
            (Self::Python, false) => ("#2468A8", "0.22"),
            (Self::Python, true) => ("#5FB0FA", "0.26"),
            (Self::JavaScript, false) => ("#9A6B00", "0.23"),
            (Self::JavaScript, true) => ("#F6C544", "0.26"),
            (Self::TypeScript, false) => ("#1F60C4", "0.22"),
            (Self::TypeScript, true) => ("#5EA2FF", "0.26"),
            (Self::Html, false) => ("#C2421B", "0.22"),
            (Self::Html, true) => ("#FF7E57", "0.26"),
            (Self::Css, false) => ("#4457D9", "0.22"),
            (Self::Css, true) => ("#8294FF", "0.26"),
            (Self::Json, false) => ("#168049", "0.22"),
            (Self::Json, true) => ("#45D488", "0.26"),
            (Self::Config, false) => ("#6252C7", "0.21"),
            (Self::Config, true) => ("#A395FF", "0.26"),
            (Self::BibTex, false) => ("#8B40C9", "0.22"),
            (Self::BibTex, true) => ("#C88BFF", "0.26"),
            (Self::Latex, false) => ("#117E68", "0.22"),
            (Self::Latex, true) => ("#3AD1B2", "0.26"),
            (Self::Pdf, false) => ("#C72837", "0.22"),
            (Self::Pdf, true) => ("#FF6B79", "0.26"),
            (Self::Spreadsheet, false) => ("#187E44", "0.22"),
            (Self::Spreadsheet, true) => ("#4AD183", "0.26"),
            (Self::Shell, false) => ("#167B4B", "0.22"),
            (Self::Shell, true) => ("#44CE8B", "0.26"),
            (Self::Code, false) => ("#4A56D4", "0.21"),
            (Self::Code, true) => ("#8692FF", "0.26"),
            (Self::Image, false) => ("#B52E9A", "0.22"),
            (Self::Image, true) => ("#F074D7", "0.26"),
            (Self::Database, false) => ("#0A73A1", "0.22"),
            (Self::Database, true) => ("#45BFEF", "0.26"),
            (Self::Generic, false) => ("#1F6EC4", "0.20"),
            (Self::Generic, true) => ("#65B0FF", "0.25"),
        }
    }

    /// Generates the complete `48x48` pure-vector SVG markup for this filetype icon.
    #[must_use]
    pub fn to_svg(self, dark_mode: bool) -> String {
        let (c, op) = self.palette(dark_mode);
        let accent2 = if dark_mode { "#F6C544" } else { "#9A6B00" };

        // Specialized non-page silhouettes for Image & Database; crisp folded document sheet with
        // distinctive emblem for all file/code/markup types.
        match self {
            Self::Image => format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="48" height="48" fill="none">
  <rect x="6" y="8" width="36" height="32" rx="4.5" fill="{c}" fill-opacity="{op}" stroke="{c}" stroke-width="2.4" stroke-linejoin="round"/>
  <circle cx="16.5" cy="17.5" r="3.4" fill="{c}"/>
  <path d="M8.5 34.5L19.5 23.5L27 31L31.5 26.5L39.5 34.5" stroke="{c}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"#
            ),
            Self::Database => format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="48" height="48" fill="none">
  <ellipse cx="24" cy="12" rx="15" ry="5.5" fill="{c}" fill-opacity="{op}" stroke="{c}" stroke-width="2.4"/>
  <path d="M9 12v24c0 3 6.7 5.5 15 5.5s15-2.5 15-5.5V12" fill="{c}" fill-opacity="{op}" stroke="{c}" stroke-width="2.4" stroke-linejoin="round"/>
  <path d="M9 24c0 3 6.7 5.5 15 5.5s15-2.5 15-5.5" stroke="{c}" stroke-width="2.3"/>
</svg>"#
            ),
            _ => {
                let inner = match self {
                    Self::Typst => format!(
                        r#"<path d="M15.5 22.5h17M24 22.5v13.5M20.5 36h7" stroke="{c}" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Markdown => format!(
                        r#"<path d="M13.5 34V22.5l5.5 6.2 5.5-6.2V34M31.5 22.5v10.5M28 29.8l3.5 3.6 3.5-3.6" stroke="{c}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::PlainText => format!(
                        r#"<path d="M14.5 22h19M14.5 28.5h19M14.5 35h12.5" stroke="{c}" stroke-width="2.5" stroke-linecap="round"/>"#
                    ),
                    Self::Note => format!(
                        r#"<path d="M14.5 23h13M14.5 29h9.5M14.5 35h8" stroke="{c}" stroke-width="2.4" stroke-linecap="round"/>
  <path d="M26 35.5l8.8-8.8 3.2 3.2-8.8 8.8-4.2 1 1-4.2Z" fill="{c}" fill-opacity="0.32" stroke="{c}" stroke-width="2.1" stroke-linejoin="round"/>"#
                    ),
                    Self::Rust => format!(
                        r#"<circle cx="24" cy="29" r="6.8" stroke="{c}" stroke-width="2.6"/>
  <circle cx="24" cy="29" r="2.3" fill="{c}"/>
  <path d="M24 19.5v2.4M24 36.1v2.4M14.5 29h2.4M31.1 29h2.4M17.3 22.3l1.7 1.7M29 34l1.7 1.7M30.7 22.3L29 24M19 34l-1.7 1.7" stroke="{c}" stroke-width="2.3" stroke-linecap="round"/>"#
                    ),
                    Self::Python => format!(
                        r#"<path d="M18 27.5v-4.2a3.3 3.3 0 0 1 3.3-3.3h5.4a3.3 3.3 0 0 1 3.3 3.3v2.4a3.3 3.3 0 0 1-3.3 3.3h-5.4a3.3 3.3 0 0 0-3.3 3.3v2.2a3.3 3.3 0 0 0 3.3 3.3h5.4a3.3 3.3 0 0 0 3.3-3.3v-4.2" stroke="{c}" stroke-width="2.5" stroke-linecap="round"/>
  <circle cx="21.5" cy="23.2" r="1.4" fill="{c}"/>
  <circle cx="26.5" cy="34.8" r="1.4" fill="{accent2}"/>"#
                    ),
                    Self::JavaScript => format!(
                        r#"<path d="M19.5 22v11a3 3 0 0 1-3 3h-1.8M32.5 24.4a3.2 3.2 0 0 0-3-2.2h-1.8a2.8 2.8 0 0 0 0 5.6h2.2a2.9 2.9 0 0 1 0 5.8h-2.1a3.3 3.3 0 0 1-3.1-2.2" stroke="{c}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::TypeScript => format!(
                        r#"<path d="M13.5 22.5h9M18 22.5V36M33 24.4a3.2 3.2 0 0 0-3-2.1h-1.6a2.7 2.7 0 0 0 0 5.4h2a2.9 2.9 0 0 1 0 5.8h-1.9a3.2 3.2 0 0 1-3-2.1" stroke="{c}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Html => format!(
                        r#"<path d="M19 23l-5.5 6 5.5 6M29 23l5.5 6-5.5 6M26 21.5l-4 15" stroke="{c}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Css => format!(
                        r#"<path d="M19 21.5l-2.5 15M29 21.5l-2.5 15M14 26h18.5M13 32h18.5" stroke="{c}" stroke-width="2.5" stroke-linecap="round"/>"#
                    ),
                    Self::Json => format!(
                        r#"<path d="M19 21.5c-2.6 0-3.2 1.4-3.2 3.6v1.6c0 1.3-.9 2.3-2.3 2.3 1.4 0 2.3 1 2.3 2.3v1.6c0 2.2.6 3.6 3.2 3.6M29 21.5c2.6 0 3.2 1.4 3.2 3.6v1.6c0 1.3.9 2.3 2.3 2.3-1.4 0-2.3 1-2.3 2.3v1.6c0 2.2-.6 3.6-3.2 3.6" stroke="{c}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Config => format!(
                        r#"<path d="M14.5 23.5h19M14.5 34h19" stroke="{c}" stroke-width="2.4" stroke-linecap="round"/>
  <circle cx="20.5" cy="23.5" r="2.7" fill="{c}"/>
  <circle cx="28.5" cy="34" r="2.7" fill="{c}"/>"#
                    ),
                    Self::BibTex => format!(
                        r#"<circle cx="24" cy="29" r="3.4" stroke="{c}" stroke-width="2.3"/>
  <path d="M27.4 25.6v4.6a2.3 2.3 0 0 0 4.6 0V29a8 8 0 1 0-3.2 6.4" stroke="{c}" stroke-width="2.3" stroke-linecap="round"/>"#
                    ),
                    Self::Latex => format!(
                        r#"<path d="M31.5 22h-14l8 7-8 7h14" stroke="{c}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Pdf => format!(
                        r#"<rect x="13" y="23" width="22" height="12.5" rx="3" fill="{c}" fill-opacity="0.28" stroke="{c}" stroke-width="2.2"/>
  <path d="M17.5 32.5v-6.5h2.8a2.1 2.1 0 0 1 0 4.2h-2.8M25 26h2.2a3.2 3.2 0 0 1 0 6.5H25V26ZM31.5 32.5v-6.5h3.5M31.5 29.2h2.6" stroke="{c}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Spreadsheet => format!(
                        r#"<rect x="13.5" y="21.5" width="21" height="14.5" rx="2.2" stroke="{c}" stroke-width="2.3"/>
  <path d="M13.5 26.8h21M13.5 31.5h21M21 21.5v14.5M28 21.5v14.5" stroke="{c}" stroke-width="2"/>"#
                    ),
                    Self::Shell => format!(
                        r#"<path d="M15 24l6 5-6 5M24 34h9" stroke="{c}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Code => format!(
                        r#"<path d="M19.5 23l-5.5 6 5.5 6M28.5 23l5.5 6-5.5 6" stroke="{c}" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>"#
                    ),
                    Self::Generic | Self::Image | Self::Database => format!(
                        r#"<path d="M15 23h18M15 29.5h18M15 35.5h11" stroke="{c}" stroke-width="2.4" stroke-linecap="round"/>"#
                    ),
                };

                format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="48" height="48" fill="none">
  <path d="M8.5 5.5h19.5L39.5 17v23.5a2.5 2.5 0 0 1-2.5 2.5H11a2.5 2.5 0 0 1-2.5-2.5V5.5Z" fill="{c}" fill-opacity="{op}" stroke="{c}" stroke-width="2.4" stroke-linejoin="round"/>
  <path d="M28 5.5V17h11.5" stroke="{c}" stroke-width="2.3" stroke-linejoin="round"/>
  {inner}
</svg>"#
                )
            }
        }
    }

    /// Lazily cached `data:image/svg+xml;base64,...` URI for Light or Dark mode.
    #[must_use]
    pub fn data_uri(self, dark_mode: bool) -> String {
        const TOTAL: usize = FileTypeIcon::COUNT * 2;
        static CACHE: [OnceLock<String>; TOTAL] = [const { OnceLock::new() }; TOTAL];
        let slot = self.index() * 2 + usize::from(dark_mode);
        CACHE[slot]
            .get_or_init(|| {
                use base64::Engine as _;
                let markup = self.to_svg(dark_mode);
                format!(
                    "data:image/svg+xml;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(markup.as_bytes())
                )
            })
            .clone()
    }
}

/// Renders a reactive, crisp filetype SVG icon sized by `size_px` that adapts live to Light/Dark mode.
pub fn file_type_icon_view(
    kind: FileTypeIcon,
    size_px: impl Fn() -> f32 + Copy + 'static,
) -> impl IntoElement {
    svg(move || {
        let _ = nsh_base::theme();
        let is_dark = nsh_core::prelude::dark();
        kind.data_uri(is_dark)
    })
    .w(move || px(size_px()))
    .h(move || px(size_px()))
    .flex_shrink(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_common_filenames_to_distinct_filetype_icons() {
        assert_eq!(
            FileTypeIcon::from_filename("paper.typ"),
            FileTypeIcon::Typst
        );
        assert_eq!(
            FileTypeIcon::from_filename("abel_okojunu_nov_2026_dsmlai.typ"),
            FileTypeIcon::Typst
        );
        assert_eq!(
            FileTypeIcon::from_filename("2026-12-10-data_scientist_north_hires.txt"),
            FileTypeIcon::PlainText
        );
        assert_eq!(
            FileTypeIcon::from_filename("README.md"),
            FileTypeIcon::Markdown
        );
        assert_eq!(FileTypeIcon::from_filename("main.rs"), FileTypeIcon::Rust);
        assert_eq!(
            FileTypeIcon::from_filename("train.py"),
            FileTypeIcon::Python
        );
        assert_eq!(
            FileTypeIcon::from_filename("app.tsx"),
            FileTypeIcon::TypeScript
        );
        assert_eq!(
            FileTypeIcon::from_filename("refs.bib"),
            FileTypeIcon::BibTex
        );
        assert_eq!(
            FileTypeIcon::from_filename("thesis.tex"),
            FileTypeIcon::Latex
        );
        assert_eq!(FileTypeIcon::from_filename("report.pdf"), FileTypeIcon::Pdf);
        assert_eq!(
            FileTypeIcon::from_filename("data.csv"),
            FileTypeIcon::Spreadsheet
        );
        assert_eq!(
            FileTypeIcon::from_filename("Cargo.toml"),
            FileTypeIcon::Config
        );
        assert_eq!(
            FileTypeIcon::from_filename("settings.json"),
            FileTypeIcon::Json
        );
        assert_eq!(
            FileTypeIcon::from_filename("figure.png"),
            FileTypeIcon::Image
        );
        assert_eq!(
            FileTypeIcon::from_filename("schema.sql"),
            FileTypeIcon::Database
        );
    }

    #[test]
    fn all_filetype_svgs_parse_and_rasterize_in_light_and_dark_modes() {
        assert_eq!(FileTypeIcon::ALL.len(), FileTypeIcon::COUNT);
        for kind in FileTypeIcon::ALL {
            for dark in [false, true] {
                let markup = kind.to_svg(dark);
                let drawing = nsh_core::svg::drawing(&markup)
                    .unwrap_or_else(|e| panic!("{kind:?} (dark={dark}) failed svg::drawing: {e}"));
                assert!(
                    !drawing.ops.is_empty(),
                    "{kind:?} (dark={dark}) produced empty drawing ops"
                );
                let raster = nsh_core::svg::rasterize(markup.as_bytes(), 48).unwrap_or_else(|e| {
                    panic!("{kind:?} (dark={dark}) failed svg::rasterize: {e}")
                });
                let visible = raster
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|px| px[3] > 24)
                    .count();
                assert!(
                    visible > 80,
                    "{kind:?} (dark={dark}) rendered too few visible pixels: {visible}"
                );
                assert!(
                    kind.data_uri(dark)
                        .starts_with("data:image/svg+xml;base64,")
                );
            }
        }
    }

    fn hex_luminance(hex: &str) -> f64 {
        let hex = hex.strip_prefix('#').expect("hex color");
        let ch = |range: std::ops::Range<usize>| {
            let v = f64::from(u8::from_str_radix(&hex[range], 16).expect("hex byte")) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(0..2) + 0.7152 * ch(2..4) + 0.0722 * ch(4..6)
    }

    fn hex_contrast(a: &str, b: &str) -> f64 {
        let la = hex_luminance(a);
        let lb = hex_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn all_filetype_icon_strokes_meet_wcag_non_text_contrast() {
        for kind in FileTypeIcon::ALL {
            let (light_stroke, _) = kind.palette(false);
            for light_surface in ["#D5D6DB", "#CFD1D8"] {
                let ratio = hex_contrast(light_stroke, light_surface);
                assert!(
                    ratio >= 3.0,
                    "Light {kind:?} stroke {light_stroke} on {light_surface} contrast {ratio:.2}:1 < 3.0:1"
                );
            }
            let (dark_stroke, _) = kind.palette(true);
            for dark_surface in ["#282A36", "#1E1F29"] {
                let ratio = hex_contrast(dark_stroke, dark_surface);
                assert!(
                    ratio >= 3.0,
                    "Dark {kind:?} stroke {dark_stroke} on {dark_surface} contrast {ratio:.2}:1 < 3.0:1"
                );
            }
        }
    }
}
