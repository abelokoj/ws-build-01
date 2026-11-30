//! Native OS drag-and-drop file handling for Ecclesia Editor.
//!
//! Converts platform `file://` URIs (Windows drive paths, UNC paths, POSIX paths, percent-encoded
//! UTF-8 filenames) into local [`PathBuf`]s, filters supported text/code/Typst/Markdown files vs
//! unsupported binary blobs, and recognizes Typst-droppable image assets.

use std::path::{Path, PathBuf};

/// Maximum file size opened directly via drag-and-drop into the primary editor buffer (50 MiB).
pub const MAX_DROPPED_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Binary file extensions that should never be opened as raw text buffers on drag-and-drop.
const UNSUPPORTED_BINARY_EXTENSIONS: &[&str] = &[
    "exe", "dll", "so", "dylib", "sys", "drv", "ocx", "msi", "msp", "msix", "appx", "dmg", "pkg",
    "deb", "rpm", "iso", "img", "bin", "dat", "pdb", "obj", "o", "a", "lib", "class", "jar", "war",
    "ear", "pyc", "pyo", "wasm", "zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "cab",
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "epub", "mp3", "wav",
    "flac", "ogg", "m4a", "aac", "mp4", "mkv", "avi", "mov", "wmv", "webm", "ttf", "otf", "woff",
    "woff2", "eot", "ico", "icns", "cur", "bmp", "tiff", "tif", "psd", "ai", "sqlite", "sqlite3",
    "db", "db-wal", "db-shm", "lnk",
];

/// Image asset extensions that insert `#image(...)` when dropped onto an active Typst buffer.
const TYPST_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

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
    "svg",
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
    /// Raster image asset that can be inserted via `#image(...)` when editing a `.typ` buffer.
    TypstImageAsset,
    /// Unsupported binary file (executable, archive, media, font, database, etc.).
    UnsupportedBinary,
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
#[must_use]
pub fn classify_dropped_file(path: &Path, sample_bytes: &[u8]) -> DroppedFileKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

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
}
