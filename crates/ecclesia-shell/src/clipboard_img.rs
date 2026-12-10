//! Clipboard image reading and Typst asset saving for Ecclesia Editor.
//!
//! Supports both:
//! - Decoding `data:image/...;base64,...` URIs returned asynchronously by
//!   `nsh_core::prelude::clipboard_image()` via [`decode_clipboard_image_data_uri`], and
//! - Synchronous zero-`unsafe` Windows clipboard PNG/bitmap extraction via
//!   [`read_clipboard_image_png`], using a hidden PowerShell `-STA` helper with
//!   `CREATE_NO_WINDOW` and a `PresentationCore` fallback.
//!
//! Pasted PNG bytes are written atomically to an expanded assets folder (`$root` / `$dir`,
//! defaulting to `"$root/assets"`) with automatic incremental deduplication (`image.png`,
//! `image-1.png`, `image-2.png`, ...) and formatted as a relative `#image("...")` Typst snippet.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Default asset directory pattern used when none is configured.
pub const DEFAULT_ASSETS_DIR_PATTERN: &str = "$root/assets";

/// Standard 8-byte PNG file signature (`\x89PNG\r\n\x1a\n`).
pub const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Returns `true` when `bytes` begins with the 8-byte PNG magic header.
#[must_use]
pub fn is_valid_png(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_MAGIC.len() && bytes[..PNG_MAGIC.len()] == PNG_MAGIC
}

/// Decoded clipboard image payload paired with its Typst-compatible file extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedClipboardImage {
    /// Raw encoded image bytes.
    pub bytes: Vec<u8>,
    /// Lowercase file extension without a leading dot (`"png"`, `"jpg"`, `"gif"`, `"webp"`, or `"svg"`).
    pub extension: &'static str,
}

/// Decodes a base64 `data:` URI (such as `ClipboardImage.url` from
/// `nsh_core::prelude::clipboard_image()`) into raw bytes.
///
/// Returns `None` if `uri` is not a valid base64 `data:` URI or decodes to empty bytes.
#[must_use]
pub fn decode_clipboard_image_data_uri(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.trim().strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.ends_with(";base64") {
        return None;
    }
    let decoded = decode_base64(payload)?;
    if decoded.is_empty() {
        return None;
    }
    Some(decoded)
}

/// Decodes a base64 `data:` image URI while preserving the MIME subtype as a Typst-compatible
/// file extension (`png`, `jpg`, `gif`, `webp`, or `svg`).
///
/// Matches the encoded clipboard formats returned on Windows by NSH `0.8.1` (`#4084`).
/// Returns `None` for non-Typst formats such as `image/bmp` (`CF_DIB` fallback) so callers can
/// fall back to [`read_clipboard_image_png`] and save a lossless PNG that Typst compiles natively.
#[must_use]
pub fn decode_clipboard_image_data_uri_typed(uri: &str) -> Option<DecodedClipboardImage> {
    let rest = uri.trim().strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?.trim();
    let mime_base = mime.split(';').next().unwrap_or(mime).trim();
    let extension = if mime_base.eq_ignore_ascii_case("image/png") {
        "png"
    } else if mime_base.eq_ignore_ascii_case("image/jpeg")
        || mime_base.eq_ignore_ascii_case("image/jpg")
    {
        "jpg"
    } else if mime_base.eq_ignore_ascii_case("image/gif") {
        "gif"
    } else if mime_base.eq_ignore_ascii_case("image/webp") {
        "webp"
    } else if mime_base.eq_ignore_ascii_case("image/svg+xml") {
        "svg"
    } else {
        return None;
    };
    let bytes = decode_base64(payload)?;
    if bytes.is_empty() {
        return None;
    }
    Some(DecodedClipboardImage { bytes, extension })
}

/// Reads an image currently on the OS clipboard as PNG bytes.
///
/// On Windows, runs a hidden (`CREATE_NO_WINDOW`) single-threaded apartment (`-STA`)
/// PowerShell snippet that tries `[System.Windows.Forms.Clipboard]::GetImage()` first and
/// falls back to WPF `PresentationCore` (`[System.Windows.Clipboard]::GetImage()`).
///
/// Returns `None` gracefully when no image is on the clipboard, in headless sessions, or
/// on non-Windows platforms.
#[must_use]
pub fn read_clipboard_image_png() -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        // Try Windows Forms first (fastest for standard bitmap/DIB clipboard images),
        // then fall back to WPF PresentationCore (handles PNG / alpha clipboard formats).
        const PS_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
try {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
    $img = [System.Windows.Forms.Clipboard]::GetImage()
    if ($null -ne $img) {
        $ms = New-Object System.IO.MemoryStream
        $img.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
        $bytes = $ms.ToArray()
        $ms.Dispose()
        $img.Dispose()
        if ($bytes.Length -gt 0) {
            [Console]::Out.Write([Convert]::ToBase64String($bytes))
            exit 0
        }
    }
} catch {}
try {
    Add-Type -AssemblyName PresentationCore
    $src = [System.Windows.Clipboard]::GetImage()
    if ($null -ne $src) {
        $enc = New-Object System.Windows.Media.Imaging.PngBitmapEncoder
        $enc.Frames.Add([System.Windows.Media.Imaging.BitmapFrame]::Create($src))
        $ms = New-Object System.IO.MemoryStream
        $enc.Save($ms)
        $bytes = $ms.ToArray()
        $ms.Dispose()
        if ($bytes.Length -gt 0) {
            [Console]::Out.Write([Convert]::ToBase64String($bytes))
            exit 0
        }
    }
} catch {}
exit 1
"#;

        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-Command",
                PS_SCRIPT,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;

        if !output.status.success() || output.stdout.is_empty() {
            return None;
        }
        let b64 = std::str::from_utf8(&output.stdout).ok()?.trim();
        if b64.is_empty() {
            return None;
        }
        let png_bytes = decode_base64(b64)?;
        if is_valid_png(&png_bytes) {
            Some(png_bytes)
        } else {
            None
        }
    }

    #[cfg(not(windows))]
    {
        None
    }
}

/// Expands an assets directory pattern containing `$root` and/or `$dir` placeholders.
///
/// - An empty or whitespace-only pattern defaults to [`DEFAULT_ASSETS_DIR_PATTERN`]
///   (`"$root/assets"`).
/// - `$root` expands to `workspace_root`.
/// - `$dir` expands to `active_file_dir.unwrap_or(workspace_root)`.
/// - Plain relative patterns without placeholders are resolved relative to
///   `active_file_dir.unwrap_or(workspace_root)`.
#[must_use]
pub fn expand_assets_dir(
    workspace_root: &Path,
    active_file_dir: Option<&Path>,
    assets_dir_pattern: &str,
) -> PathBuf {
    let trimmed = assets_dir_pattern.trim();
    let pattern = if trimmed.is_empty() {
        DEFAULT_ASSETS_DIR_PATTERN
    } else {
        trimmed
    };

    let doc_dir = active_file_dir.unwrap_or(workspace_root);

    let (base, remainder) = if let Some(rest) = pattern.strip_prefix("$root") {
        (workspace_root.to_path_buf(), Some(rest))
    } else if let Some(rest) = pattern.strip_prefix("$dir") {
        (doc_dir.to_path_buf(), Some(rest))
    } else {
        let root_str = workspace_root.to_string_lossy();
        let dir_str = doc_dir.to_string_lossy();
        let expanded = pattern
            .replace("$root", root_str.as_ref())
            .replace("$dir", dir_str.as_ref());
        let p = PathBuf::from(&expanded);
        if p.is_absolute() {
            return normalize_lexical(&p);
        }
        let mut combined = doc_dir.to_path_buf();
        push_slash_segments(&mut combined, &expanded);
        return normalize_lexical(&combined);
    };

    let mut out = base;
    if let Some(rest) = remainder {
        let root_str = workspace_root.to_string_lossy();
        let dir_str = doc_dir.to_string_lossy();
        let expanded_rest = rest
            .replace("$root", root_str.as_ref())
            .replace("$dir", dir_str.as_ref());
        push_slash_segments(&mut out, &expanded_rest);
    }
    normalize_lexical(&out)
}

/// Saves encoded image bytes from the clipboard into the resolved assets directory with
/// incremental filename deduplication (`image.<ext>`, `image-1.<ext>`, ...) and atomic file
/// placement, returning `(saved_path, relative_typst_snippet)`.
///
/// Non-alphanumeric characters are stripped from `extension`; empty extensions default to `"png"`.
///
/// # Errors
///
/// Returns an `Err(String)` if `image_bytes` is empty, the assets directory cannot be created,
/// or writing/moving the image file fails.
pub fn save_clipboard_image_to_assets(
    workspace_root: &Path,
    active_file_dir: Option<&Path>,
    assets_dir_pattern: &str,
    image_bytes: &[u8],
    extension: &str,
) -> Result<(PathBuf, String), String> {
    if image_bytes.is_empty() {
        return Err("Clipboard image payload is empty".to_owned());
    }

    let clean_ext: String = extension
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let ext = if clean_ext.is_empty() {
        "png"
    } else {
        clean_ext.as_str()
    };

    let target_dir = expand_assets_dir(workspace_root, active_file_dir, assets_dir_pattern);
    fs::create_dir_all(&target_dir).map_err(|err| {
        format!(
            "Failed to create assets directory '{}': {err}",
            target_dir.display()
        )
    })?;

    let saved_path = write_deduplicated_image_atomically(&target_dir, image_bytes, ext)?;

    let base_dir = active_file_dir.unwrap_or(workspace_root);
    let rel_path = compute_relative_typst_path(base_dir, &saved_path);
    let escaped = escape_typst_string(&rel_path);
    let snippet = format!("#image(\"{escaped}\")");

    Ok((saved_path, snippet))
}

/// Saves PNG bytes from the clipboard into the resolved assets directory with incremental
/// filename deduplication (`image.png`, `image-1.png`, `image-2.png`, ...) and atomic file
/// placement, returning `(saved_path, relative_typst_snippet)`.
///
/// The returned Typst snippet uses a normalized forward-slash path relative to
/// `active_file_dir.unwrap_or(workspace_root)`, e.g. `#image("assets/image-1.png")`.
///
/// # Errors
///
/// Returns an `Err(String)` if `png_bytes` is empty, the assets directory cannot be created,
/// or writing/moving the image file fails.
pub fn save_clipboard_png_to_assets(
    workspace_root: &Path,
    active_file_dir: Option<&Path>,
    assets_dir_pattern: &str,
    png_bytes: &[u8],
) -> Result<(PathBuf, String), String> {
    save_clipboard_image_to_assets(
        workspace_root,
        active_file_dir,
        assets_dir_pattern,
        png_bytes,
        "png",
    )
}

fn write_deduplicated_image_atomically(
    target_dir: &Path,
    image_bytes: &[u8],
    extension: &str,
) -> Result<PathBuf, String> {
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = target_dir.join(format!(".ecclesia-clipboard-{pid}-{seq}.tmp"));

    let write_res = (|| -> std::io::Result<()> {
        let mut tmp_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        tmp_file.write_all(image_bytes)?;
        tmp_file.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to write temporary clipboard image '{}': {err}",
            tmp_path.display()
        ));
    }

    for idx in 0u32..100_000 {
        let file_name = if idx == 0 {
            format!("image.{extension}")
        } else {
            format!("image-{idx}.{extension}")
        };
        let candidate = target_dir.join(&file_name);
        if candidate.exists() {
            continue;
        }

        // Prefer hard_link + remove_file so concurrent pastes never overwrite an existing file.
        match fs::hard_link(&tmp_path, &candidate) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_path);
                return Ok(candidate);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                // Filesystems without hard-link support (e.g. FAT32/exFAT): fall back to rename.
                if !candidate.exists() {
                    match fs::rename(&tmp_path, &candidate) {
                        Ok(()) => return Ok(candidate),
                        Err(err) => {
                            let _ = fs::remove_file(&tmp_path);
                            return Err(format!(
                                "Failed to persist clipboard image to '{}': {err}",
                                candidate.display()
                            ));
                        }
                    }
                }
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(format!(
        "Exhausted image filename slots in '{}'",
        target_dir.display()
    ))
}

fn push_slash_segments(out: &mut PathBuf, raw: &str) {
    for part in raw.split(['/', '\\']) {
        if !part.is_empty() && part != "." {
            out.push(part);
        }
    }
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

fn path_to_forward_slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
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

    if common == 0 && norm_base.is_absolute() && norm_target.is_absolute() {
        return path_to_forward_slashes(&norm_target);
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

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;

    for &b in input.as_bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(label: &str) -> PathBuf {
        let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ecclesia_clipboard_img_test_{}_{}_{}",
            label,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn minimal_png_bytes() -> Vec<u8> {
        let mut bytes = PNG_MAGIC.to_vec();
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R']);
        bytes
    }

    #[test]
    fn expands_root_and_dir_asset_patterns() {
        let root = Path::new(r"C:\workspace\paper");
        let chapter = Path::new(r"C:\workspace\paper\chapters");

        assert_eq!(
            expand_assets_dir(root, Some(chapter), "$root/assets"),
            PathBuf::from(r"C:\workspace\paper\assets")
        );
        assert_eq!(
            expand_assets_dir(root, Some(chapter), ""),
            PathBuf::from(r"C:\workspace\paper\assets")
        );
        assert_eq!(
            expand_assets_dir(root, Some(chapter), "$dir/figures"),
            PathBuf::from(r"C:\workspace\paper\chapters\figures")
        );
        assert_eq!(
            expand_assets_dir(root, None, "$dir/figures"),
            PathBuf::from(r"C:\workspace\paper\figures")
        );
        assert_eq!(
            expand_assets_dir(root, Some(chapter), "img/pasted"),
            PathBuf::from(r"C:\workspace\paper\chapters\img\pasted")
        );
    }

    #[test]
    fn deduplicates_filenames_and_formats_relative_typst_snippets() {
        let root = make_temp_dir("dedup");
        let png = minimal_png_bytes();

        let (p0, s0) =
            save_clipboard_png_to_assets(&root, None, "$root/assets", &png).expect("first save");
        let (p1, s1) =
            save_clipboard_png_to_assets(&root, None, "$root/assets", &png).expect("second save");
        let (p2, s2) =
            save_clipboard_png_to_assets(&root, None, "$root/assets", &png).expect("third save");

        assert_eq!(p0.file_name().and_then(|n| n.to_str()), Some("image.png"));
        assert_eq!(p1.file_name().and_then(|n| n.to_str()), Some("image-1.png"));
        assert_eq!(p2.file_name().and_then(|n| n.to_str()), Some("image-2.png"));

        assert_eq!(s0, r#"#image("assets/image.png")"#);
        assert_eq!(s1, r#"#image("assets/image-1.png")"#);
        assert_eq!(s2, r#"#image("assets/image-2.png")"#);

        assert_eq!(fs::read(&p0).unwrap(), png);
        assert_eq!(fs::read(&p1).unwrap(), png);
        assert_eq!(fs::read(&p2).unwrap(), png);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn formats_parent_and_dir_relative_paths_for_nested_typst_files() {
        let root = make_temp_dir("nested");
        let chapter_dir = root.join("sections").join("intro");
        fs::create_dir_all(&chapter_dir).expect("create nested dir");
        let png = minimal_png_bytes();

        // Saving to `$root/assets` from `sections/intro` yields `../../assets/image.png`.
        let (p_root, s_root) =
            save_clipboard_png_to_assets(&root, Some(&chapter_dir), "$root/assets", &png)
                .expect("save under $root/assets");
        assert!(p_root.exists());
        assert_eq!(s_root, r#"#image("../../assets/image.png")"#);

        // Saving to `$dir/img` from `sections/intro` yields `img/image.png`.
        let (p_dir, s_dir) =
            save_clipboard_png_to_assets(&root, Some(&chapter_dir), "$dir/img", &png)
                .expect("save under $dir/img");
        assert!(p_dir.exists());
        assert_eq!(s_dir, r#"#image("img/image.png")"#);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn decodes_nsh_clipboard_data_uri_and_validates_png() {
        // Base64 of PNG_MAGIC: 89 50 4E 47 0D 0A 1A 0A -> iVBORw0KGgo=
        let decoded = decode_clipboard_image_data_uri("data:image/png;base64,iVBORw0KGgo=")
            .expect("valid data URI");
        assert_eq!(decoded, PNG_MAGIC);
        assert!(is_valid_png(&decoded));

        assert_eq!(
            decode_clipboard_image_data_uri("https://example.com/a.png"),
            None
        );
        assert_eq!(
            decode_clipboard_image_data_uri("data:text/plain,hello"),
            None
        );
    }

    #[test]
    fn rejects_empty_png_payload() {
        let root = make_temp_dir("empty");
        let err = save_clipboard_png_to_assets(&root, None, "$root/assets", &[])
            .expect_err("empty bytes must error");
        assert!(err.contains("empty"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn decodes_typed_encoded_clipboard_formats_and_defers_bmp() {
        let jpeg = decode_clipboard_image_data_uri_typed("data:image/jpeg;base64,/9j/4AAQ")
            .expect("jpeg data URI");
        assert_eq!(jpeg.extension, "jpg");
        assert_eq!(jpeg.bytes, vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]);

        let webp = decode_clipboard_image_data_uri_typed("data:image/webp;base64,UklGRg==")
            .expect("webp data URI");
        assert_eq!(webp.extension, "webp");
        assert_eq!(webp.bytes, b"RIFF");

        let gif = decode_clipboard_image_data_uri_typed("data:image/gif;base64,R0lGODlh")
            .expect("gif data URI");
        assert_eq!(gif.extension, "gif");
        assert_eq!(gif.bytes, b"GIF89a");

        // BMP fallback from Windows CF_DIB returns None so caller converts to PNG for Typst.
        assert_eq!(
            decode_clipboard_image_data_uri_typed("data:image/bmp;base64,Qk0="),
            None
        );
    }

    #[test]
    fn saves_encoded_clipboard_images_with_matching_extensions() {
        let root = make_temp_dir("typed_ext");
        let jpeg_bytes = [0xFF, 0xD8, 0xFF, 0xE0];

        let (p0, s0) =
            save_clipboard_image_to_assets(&root, None, "$root/assets", &jpeg_bytes, "jpg")
                .expect("first jpeg save");
        let (p1, s1) =
            save_clipboard_image_to_assets(&root, None, "$root/assets", &jpeg_bytes, ".JPG")
                .expect("second jpeg save");

        assert_eq!(p0.file_name().and_then(|n| n.to_str()), Some("image.jpg"));
        assert_eq!(p1.file_name().and_then(|n| n.to_str()), Some("image-1.jpg"));
        assert_eq!(s0, r#"#image("assets/image.jpg")"#);
        assert_eq!(s1, r#"#image("assets/image-1.jpg")"#);

        let _ = fs::remove_dir_all(&root);
    }
}
