//! Native OS drag-and-drop file handling and Tinymist smart asset formatting for Ecclesia Editor.
//!
//! Converts platform `file://` URIs (Windows drive paths, UNC paths, POSIX paths, percent-encoded
//! UTF-8 filenames) into local [`PathBuf`]s, filters supported text/code/Typst/Markdown files vs
//! unsupported binary blobs, recognizes all 12 Tinymist Typst resource drop categories (including
//! `.svg`, `.webp`, `.typ`, `.bib`, `.csv`, `.json`/`.jsonc`, `.toml`, `.yaml`/`.yml`, `.md`,
//! `.tex`, `.xlsx`, `.ods`, and builtin image formats), and formats URL paste-over-selection links.

use std::path::{Component, Path, PathBuf};

/// Maximum file size opened directly via drag-and-drop into the primary editor buffer (50 MiB).
pub const MAX_DROPPED_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Binary file extensions that should never be opened as raw text buffers on drag-and-drop.
const UNSUPPORTED_BINARY_EXTENSIONS: &[&str] = &[
    "exe", "dll", "so", "dylib", "sys", "drv", "ocx", "msi", "msp", "msix", "appx", "dmg", "pkg",
    "deb", "rpm", "iso", "img", "bin", "dat", "pdb", "obj", "o", "a", "lib", "class", "jar", "war",
    "ear", "pyc", "pyo", "wasm", "zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "cab",
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "epub", "mp3", "wav",
    "flac", "ogg", "m4a", "aac", "mp4", "mkv", "avi", "mov", "wmv", "webm", "ttf", "otf", "woff",
    "woff2", "eot", "icns", "cur", "psd", "ai", "sqlite", "sqlite3", "db", "db-wal", "db-shm",
    "lnk",
];

/// Builtin Typst image extensions formatted as `#image("rel")` (or `image("rel")` in math/code).
const TYPST_BUILTIN_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "gif", "svg", "avif", "bmp", "ico", "tif", "tiff",
];

/// Image asset extensions classified as [`DroppedFileKind::TypstImageAsset`] when dropped onto
/// an active `.typ` buffer (all builtin image formats including `.svg`, plus `.webp`).
const TYPST_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "gif", "svg", "webp", "avif", "bmp", "ico", "tif", "tiff",
];

/// Extra plain-text / markup / config extensions guaranteed to be supported in addition to all
/// 597+ Pygments lexers.
const EXTRA_TEXT_EXTENSIONS: &[&str] = &[
    "typ",
    "md",
    "markdown",
    "mdx",
    "txt",
    "text",
    "log",
    "csv",
    "tsv",
    "bib",
    "ris",
    "tex",
    "latex",
    "sty",
    "cls",
    "json",
    "jsonc",
    "json5",
    "jsonl",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "properties",
    "gitignore",
    "gitattributes",
    "editorconfig",
    "iss",
    "wxs",
    "xml",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "sql",
    "graphql",
    "gql",
    "proto",
    "lock",
    "rs",
    "py",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "c",
    "h",
    "cpp",
    "hpp",
    "cc",
    "hh",
    "cs",
    "go",
    "java",
    "kt",
    "kts",
    "swift",
    "rb",
    "php",
    "lua",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "psm1",
    "bat",
    "cmd",
    "zig",
    "nim",
    "r",
    "jl",
    "dart",
    "ex",
    "exs",
    "erl",
    "hs",
    "ml",
    "mli",
    "fs",
    "fsx",
    "clj",
    "scala",
    "vue",
    "svelte",
    "astro",
];

/// Classification of a dropped local path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DroppedFileKind {
    /// Text, code, Markdown, or Typst file supported for editing in a tab.
    EditableDocument,
    /// Image asset (including `.svg` and `.webp`) that inserts an image snippet in `.typ` buffers.
    TypstImageAsset,
    /// Unsupported binary file (executable, archive, media, font, database, etc.).
    UnsupportedBinary,
}

/// All 12 Tinymist smart resource categories supported when dropping files into a `.typ` buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypstAssetCategory {
    /// Builtin images (`.png`, `.jpg`, `.jpeg`, `.jpe`, `.gif`, `.svg`, `.avif`, `.bmp`, `.ico`, `.tif`, `.tiff`).
    BuiltinImage,
    /// WebP image rendered via `@preview/grayness`.
    WebpImage,
    /// Typst source module (`.typ`) via `#include`.
    TypstDocument,
    /// Bibliography file (`.bib`) via `#bibliography`.
    Bibliography,
    /// CSV table data (`.csv`) via `#csv`.
    CsvData,
    /// JSON / JSONC data (`.json`, `.jsonc`) via `#json`.
    JsonData,
    /// TOML data (`.toml`) via `#toml`.
    TomlData,
    /// YAML data (`.yaml`, `.yml`) via `#yaml`.
    YamlData,
    /// Markdown document (`.md`) rendered via `@preview/cmarker`.
    Markdown,
    /// LaTeX snippet/document (`.tex`) rendered via `@preview/mitex`.
    Latex,
    /// Excel workbook (`.xlsx`) parsed via `@preview/rexllent`.
    ExcelSpreadsheet,
    /// OpenDocument spreadsheet (`.ods`) decoded via `@preview/spreet`.
    OdsSpreadsheet,
}

/// Parses a `file://` URI (or plain local filesystem path) into a [`PathBuf`].
#[must_use]
pub fn parse_file_uri(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let Some(rest) = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("FILE://"))
    else {
        return Some(PathBuf::from(trimmed));
    };

    // Strip query/fragment if a host ever attached one.
    let without_frag = rest.split(['?', '#']).next().unwrap_or(rest);

    let (authority, raw_path) = if let Some(after_slash) = without_frag.strip_prefix('/') {
        ("", format!("/{after_slash}"))
    } else if let Some((host, tail)) = without_frag.split_once('/') {
        (host, format!("/{tail}"))
    } else {
        return None;
    };

    let decoded = percent_decode_utf8(&raw_path)?;

    // UNC path: `file://server/share/file.rs` -> `\\server\share\file.rs`
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        let mut unc = format!("\\\\{authority}");
        unc.push_str(&decoded.replace('/', "\\"));
        return Some(PathBuf::from(unc));
    }

    // Windows drive path: `/C:/dir/file.typ` -> `C:\dir\file.typ`
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        let win = decoded[1..].replace('/', "\\");
        return Some(PathBuf::from(win));
    }

    Some(PathBuf::from(decoded))
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Classifies whether `path` (with optional leading `sample_bytes`) is supported by Ecclesia Editor.
///
/// All Typst image assets — including `.svg`, `.webp`, `.png`, `.jpg`, `.jpeg`, `.jpe`, `.gif`,
/// `.avif`, `.bmp`, `.ico`, `.tif`, `.tiff` — classify as [`DroppedFileKind::TypstImageAsset`]
/// so dropping an `.svg` onto an active `.typ` buffer inserts `#image(...)` instead of opening
/// raw XML as a text buffer.
#[must_use]
pub fn classify_dropped_file(path: &Path, sample_bytes: &[u8]) -> DroppedFileKind {
    let ext = lowercase_extension(path);

    if let Some(ref ext_str) = ext {
        if TYPST_IMAGE_EXTENSIONS.contains(&ext_str.as_str()) {
            return DroppedFileKind::TypstImageAsset;
        }
        if UNSUPPORTED_BINARY_EXTENSIONS.contains(&ext_str.as_str()) {
            return DroppedFileKind::UnsupportedBinary;
        }
        if EXTRA_TEXT_EXTENSIONS.contains(&ext_str.as_str()) {
            return DroppedFileKind::EditableDocument;
        }
    }

    let file_name = path.file_name().and_then(|n| n.to_str());
    let sample_str = std::str::from_utf8(sample_bytes).unwrap_or("");
    if ecclesia_editor::detect_language(file_name, sample_str).is_some() {
        return DroppedFileKind::EditableDocument;
    }

    // Allow extensionless / custom text files when they do not look like binary blobs.
    if looks_like_text(sample_bytes) {
        DroppedFileKind::EditableDocument
    } else {
        DroppedFileKind::UnsupportedBinary
    }
}

/// Identifies which of the 12 Tinymist resource categories `path` belongs to, if any.
#[must_use]
pub fn classify_typst_asset(path: &Path) -> Option<TypstAssetCategory> {
    let ext = lowercase_extension(path)?;
    let ext_str = ext.as_str();
    if TYPST_BUILTIN_IMAGE_EXTENSIONS.contains(&ext_str) {
        return Some(TypstAssetCategory::BuiltinImage);
    }
    match ext_str {
        "webp" => Some(TypstAssetCategory::WebpImage),
        "typ" => Some(TypstAssetCategory::TypstDocument),
        "bib" => Some(TypstAssetCategory::Bibliography),
        "csv" => Some(TypstAssetCategory::CsvData),
        "json" | "jsonc" => Some(TypstAssetCategory::JsonData),
        "toml" => Some(TypstAssetCategory::TomlData),
        "yaml" | "yml" => Some(TypstAssetCategory::YamlData),
        "md" => Some(TypstAssetCategory::Markdown),
        "tex" => Some(TypstAssetCategory::Latex),
        "xlsx" => Some(TypstAssetCategory::ExcelSpreadsheet),
        "ods" => Some(TypstAssetCategory::OdsSpreadsheet),
        _ => None,
    }
}

/// Returns `true` if `path` matches any of the 12 Tinymist smart asset drop categories.
#[must_use]
pub fn is_typst_smart_asset(path: &Path) -> bool {
    classify_typst_asset(path).is_some()
}

/// Formats a dropped asset file into an idiomatic Typst snippet covering all 12 Tinymist
/// resource categories:
///
/// 1. Builtin images (`.png`, `.jpg`, `.jpeg`, `.jpe`, `.gif`, `.svg`, `.avif`, `.bmp`, `.ico`, `.tif`, `.tiff`)
///    -> `#image("rel")` (or `image("rel")` when `in_math` is `true`)
/// 2. `.webp` -> `#import "@preview/grayness:0.1.0": grayscale-image\n#grayscale-image(read("rel", encoding: none))`
/// 3. `.typ` -> `#include "rel"`
/// 4. `.bib` -> `#bibliography("rel")`
/// 5. `.csv` -> `#csv("rel")`
/// 6. `.json` / `.jsonc` -> `#json("rel")`
/// 7. `.toml` -> `#toml("rel")`
/// 8. `.yaml` / `.yml` -> `#yaml("rel")`
/// 9. `.md` -> `#import "@preview/cmarker:0.1.6"\n#cmarker.render(read("rel"))`
/// 10. `.tex` -> `#import "@preview/mitex:0.2.5": mitex\n#mitex(read("rel"))`
/// 11. `.xlsx` -> `#import "@preview/rexllent:0.2.0": xlsx-parser\n#xlsx-parser(read("rel", encoding: none))`
/// 12. `.ods` -> `#import "@preview/spreet:0.1.0"\n#spreet.decode(read("rel", encoding: none))`
#[must_use]
pub fn format_typst_dropped_asset(path: &Path, base_dir: &Path, in_math: bool) -> String {
    let rel = compute_relative_typst_path(base_dir, path);
    let escaped = escape_typst_string(&rel);
    let prefix = if in_math { "" } else { "#" };

    match classify_typst_asset(path) {
        Some(TypstAssetCategory::BuiltinImage) => format!("{prefix}image(\"{escaped}\")"),
        Some(TypstAssetCategory::WebpImage) => format!(
            "{prefix}import \"@preview/grayness:0.1.0\": grayscale-image\n{prefix}grayscale-image(read(\"{escaped}\", encoding: none))"
        ),
        Some(TypstAssetCategory::TypstDocument) => format!("{prefix}include \"{escaped}\""),
        Some(TypstAssetCategory::Bibliography) => format!("{prefix}bibliography(\"{escaped}\")"),
        Some(TypstAssetCategory::CsvData) => format!("{prefix}csv(\"{escaped}\")"),
        Some(TypstAssetCategory::JsonData) => format!("{prefix}json(\"{escaped}\")"),
        Some(TypstAssetCategory::TomlData) => format!("{prefix}toml(\"{escaped}\")"),
        Some(TypstAssetCategory::YamlData) => format!("{prefix}yaml(\"{escaped}\")"),
        Some(TypstAssetCategory::Markdown) => format!(
            "{prefix}import \"@preview/cmarker:0.1.6\"\n{prefix}cmarker.render(read(\"{escaped}\"))"
        ),
        Some(TypstAssetCategory::Latex) => format!(
            "{prefix}import \"@preview/mitex:0.2.5\": mitex\n{prefix}mitex(read(\"{escaped}\"))"
        ),
        Some(TypstAssetCategory::ExcelSpreadsheet) => format!(
            "{prefix}import \"@preview/rexllent:0.2.0\": xlsx-parser\n{prefix}xlsx-parser(read(\"{escaped}\", encoding: none))"
        ),
        Some(TypstAssetCategory::OdsSpreadsheet) => format!(
            "{prefix}import \"@preview/spreet:0.1.0\"\n{prefix}spreet.decode(read(\"{escaped}\", encoding: none))"
        ),
        None => format!("{prefix}read(\"{escaped}\")"),
    }
}

/// Wraps a non-empty editor selection in a Typst `#link(...)` call when `clipboard_text` is
/// an `http://` or `https://` URL.
///
/// - Markup mode (`in_math == false`): `#link("url")[selection]`
/// - Math mode (`in_math == true`): `#link("url", $selection$)`
///
/// Returns `None` when `clipboard_text` is not a valid HTTP(S) URL or `selected_text` is empty
/// or whitespace-only.
#[must_use]
pub fn format_url_paste_over_selection(
    clipboard_text: &str,
    selected_text: &str,
    in_math: bool,
) -> Option<String> {
    if selected_text.trim().is_empty() {
        return None;
    }

    let url = clipboard_text.trim();
    if !is_http_url(url) {
        return None;
    }

    let escaped_url = escape_typst_string(url);
    if in_math {
        Some(format!("#link(\"{escaped_url}\", ${selected_text}$)"))
    } else {
        Some(format!("#link(\"{escaped_url}\")[{selected_text}]"))
    }
}

fn is_http_url(candidate: &str) -> bool {
    let rest = if candidate.len() >= 8 && candidate[..8].eq_ignore_ascii_case("https://") {
        &candidate[8..]
    } else if candidate.len() >= 7 && candidate[..7].eq_ignore_ascii_case("http://") {
        &candidate[7..]
    } else {
        return false;
    };

    if rest.is_empty() || candidate.chars().any(char::is_whitespace) {
        return false;
    }

    // Require a non-empty authority/host before any `/`, `?`, or `#`.
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
}

fn lowercase_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn component_eq(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

fn compute_relative_typst_path(base_dir: &Path, target: &Path) -> String {
    let norm_base = normalize_lexical(base_dir);
    let norm_target = normalize_lexical(target);

    let base_comps: Vec<Component<'_>> = norm_base.components().collect();
    let target_comps: Vec<Component<'_>> = norm_target.components().collect();

    let mut common = 0usize;
    while common < base_comps.len()
        && common < target_comps.len()
        && component_eq(&base_comps[common], &target_comps[common])
    {
        common += 1;
    }

    // Different roots (e.g. different Windows drive letters): fall back to full forward-slash path.
    if common == 0 && norm_base.is_absolute() && norm_target.is_absolute() {
        return norm_target.to_string_lossy().replace('\\', "/");
    }

    let mut parts: Vec<String> = Vec::new();
    for _ in common..base_comps.len() {
        parts.push("..".to_owned());
    }
    for comp in &target_comps[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }

    if parts.is_empty() {
        norm_target
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    } else {
        parts.join("/")
    }
}

fn escape_typst_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}

fn looks_like_text(sample: &[u8]) -> bool {
    if sample.is_empty() {
        return true;
    }
    // Accept UTF-16 LE/BE BOM text files (decoded by `ecclesia_text::decode_bytes`).
    if sample.starts_with(&[0xFF, 0xFE]) || sample.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let inspect = &sample[..sample.len().min(8192)];
    if inspect.contains(&0) {
        return false;
    }
    let non_printable = inspect
        .iter()
        .filter(|&&b| b < 0x09 || (b > 0x0D && b < 0x20))
        .count();
    non_printable * 20 <= inspect.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_posix_and_unc_file_uris() {
        assert_eq!(
            parse_file_uri("file:///C:/Users/abelo/My%20Papers/thesis.typ"),
            Some(PathBuf::from(r"C:\Users\abelo\My Papers\thesis.typ"))
        );
        assert_eq!(
            parse_file_uri("file://localhost/D:/code/main.rs"),
            Some(PathBuf::from(r"D:\code\main.rs"))
        );
        assert_eq!(
            parse_file_uri("file://fileserver/docs/guide.md"),
            Some(PathBuf::from(r"\\fileserver\docs\guide.md"))
        );
        assert_eq!(
            parse_file_uri("file:///home/user/notes%201.txt"),
            Some(PathBuf::from("/home/user/notes 1.txt"))
        );
    }

    #[test]
    fn classifies_supported_documents_typst_images_and_binaries() {
        assert_eq!(
            classify_dropped_file(Path::new("paper.typ"), b"#set page(paper: \"a4\")"),
            DroppedFileKind::EditableDocument
        );
        assert_eq!(
            classify_dropped_file(Path::new("main.rs"), b"fn main() {}"),
            DroppedFileKind::EditableDocument
        );
        assert_eq!(
            classify_dropped_file(Path::new("Makefile"), b"all:\n\tcargo test\n"),
            DroppedFileKind::EditableDocument
        );
        assert_eq!(
            classify_dropped_file(Path::new("figure.png"), b"\x89PNG\r\n\x1a\n"),
            DroppedFileKind::TypstImageAsset
        );
        // SVG must classify as TypstImageAsset rather than opening raw XML as a text buffer.
        assert_eq!(
            classify_dropped_file(
                Path::new("diagram.svg"),
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"
            ),
            DroppedFileKind::TypstImageAsset
        );
        for ext in [
            "jpg", "jpeg", "jpe", "gif", "avif", "bmp", "ico", "tif", "tiff", "webp",
        ] {
            let file = format!("sample.{ext}");
            assert_eq!(
                classify_dropped_file(Path::new(&file), &[]),
                DroppedFileKind::TypstImageAsset,
                "expected TypstImageAsset for .{ext}"
            );
        }
        assert_eq!(
            classify_dropped_file(Path::new("app.exe"), b"MZ\x90\x00\x03\x00"),
            DroppedFileKind::UnsupportedBinary
        );
        assert_eq!(
            classify_dropped_file(Path::new("blob.unknown"), b"\x00\x01\x02\x03\x00\xff"),
            DroppedFileKind::UnsupportedBinary
        );
        assert_eq!(
            classify_dropped_file(Path::new("utf16.custom"), b"\xFF\xFEh\x00i\x00"),
            DroppedFileKind::EditableDocument
        );
    }

    #[test]
    fn formats_all_twelve_tinymist_resource_categories() {
        let base = Path::new("/proj/docs");

        // 1. Builtin images (markup & math/code)
        for ext in [
            "png", "jpg", "jpeg", "jpe", "gif", "svg", "avif", "bmp", "ico", "tif", "tiff",
        ] {
            let p = PathBuf::from(format!("/proj/docs/assets/pic.{ext}"));
            assert_eq!(
                format_typst_dropped_asset(&p, base, false),
                format!("#image(\"assets/pic.{ext}\")")
            );
            assert_eq!(
                format_typst_dropped_asset(&p, base, true),
                format!("image(\"assets/pic.{ext}\")")
            );
        }

        // 2. WebP
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/img/hero.webp"), base, false),
            "#import \"@preview/grayness:0.1.0\": grayscale-image\n#grayscale-image(read(\"img/hero.webp\", encoding: none))"
        );

        // 3. Typst module
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/chapters/ch1.typ"), base, false),
            "#include \"chapters/ch1.typ\""
        );

        // 4. BibTeX bibliography
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/refs.bib"), base, false),
            "#bibliography(\"../refs.bib\")"
        );

        // 5. CSV
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/data/metrics.csv"), base, false),
            "#csv(\"data/metrics.csv\")"
        );

        // 6. JSON & JSONC
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/data/cfg.json"), base, false),
            "#json(\"data/cfg.json\")"
        );
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/data/cfg.jsonc"), base, false),
            "#json(\"data/cfg.jsonc\")"
        );

        // 7. TOML
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/data/meta.toml"), base, false),
            "#toml(\"data/meta.toml\")"
        );

        // 8. YAML & YML
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/data/spec.yaml"), base, false),
            "#yaml(\"data/spec.yaml\")"
        );
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/data/spec.yml"), base, false),
            "#yaml(\"data/spec.yml\")"
        );

        // 9. Markdown
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/notes.md"), base, false),
            "#import \"@preview/cmarker:0.1.6\"\n#cmarker.render(read(\"notes.md\"))"
        );

        // 10. LaTeX
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/eq.tex"), base, false),
            "#import \"@preview/mitex:0.2.5\": mitex\n#mitex(read(\"eq.tex\"))"
        );

        // 11. Excel (.xlsx)
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/table.xlsx"), base, false),
            "#import \"@preview/rexllent:0.2.0\": xlsx-parser\n#xlsx-parser(read(\"table.xlsx\", encoding: none))"
        );

        // 12. OpenDocument Spreadsheet (.ods)
        assert_eq!(
            format_typst_dropped_asset(Path::new("/proj/docs/budget.ods"), base, false),
            "#import \"@preview/spreet:0.1.0\"\n#spreet.decode(read(\"budget.ods\", encoding: none))"
        );

        assert!(is_typst_smart_asset(Path::new("sheet.xlsx")));
        assert!(is_typst_smart_asset(Path::new("sheet.ods")));
        assert!(!is_typst_smart_asset(Path::new("program.rs")));
    }

    #[test]
    fn formats_url_paste_over_selection_in_markup_and_math() {
        assert_eq!(
            format_url_paste_over_selection("https://typst.app/docs", "Typst Docs", false),
            Some("#link(\"https://typst.app/docs\")[Typst Docs]".to_owned())
        );
        assert_eq!(
            format_url_paste_over_selection("  http://example.com/a?x=1  ", "alpha + beta", true),
            Some("#link(\"http://example.com/a?x=1\", $alpha + beta$)".to_owned())
        );

        // Rejects empty selection, non-HTTP(S) text, missing hosts, or multi-token clipboard text.
        assert_eq!(
            format_url_paste_over_selection("https://typst.app", "", false),
            None
        );
        assert_eq!(
            format_url_paste_over_selection("https://typst.app", "   ", false),
            None
        );
        assert_eq!(
            format_url_paste_over_selection("not a url", "selected", false),
            None
        );
        assert_eq!(
            format_url_paste_over_selection("ftp://files.example.com/a.zip", "selected", false),
            None
        );
        assert_eq!(
            format_url_paste_over_selection("https://", "selected", false),
            None
        );
        assert_eq!(
            format_url_paste_over_selection("https://a.com https://b.com", "selected", false),
            None
        );
    }
}
