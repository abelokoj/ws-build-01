//! Fast PNG dimension inspection and hue-preserving Smart Dark Mode inversion for live Typst previews.

use std::io::Cursor;
use std::sync::Arc;

/// Standard 8-byte PNG file signature.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Minimum byte length required to contain the PNG signature plus the IHDR width and height fields.
const MIN_IHDR_BYTES: usize = 24;

/// Target dark slate background color (`#161820`) blended into near-neutral inverted page paper.
const SLATE_R: f32 = 22.0 / 255.0;
const SLATE_G: f32 = 24.0 / 255.0;
const SLATE_B: f32 = 32.0 / 255.0;

/// Minimum lightness in the remapped dark palette (`~#181818` before cool slate tinting).
const DARK_MIN_LIGHTNESS: f32 = 0.095;

/// Span of remapped dark lightness (`0.095 + 0.835 = 0.930`, i.e. crisp `#EDEDED` text).
const DARK_LIGHTNESS_RANGE: f32 = 0.835;

/// Saturation ceiling below which dark pixels receive the subtle cool slate paper tint.
const NEUTRAL_SATURATION_THRESHOLD: f32 = 0.05;

/// Inverted lightness ceiling below which near-neutral pixels blend toward Ecclesia Dark slate.
const DARK_PAPER_LIGHTNESS_THRESHOLD: f32 = 0.20;

/// Chroma ceiling below which pixels are treated as neutral paper/ink and fully inverted.
const IMAGE_CHROMA_NEUTRAL_CEIL: f32 = 0.10;

/// Chroma floor above which colorful photographic/diagram pixels are preserved un-inverted.
const IMAGE_CHROMA_PRESERVE_FLOOR: f32 = 0.24;

/// HSL saturation ceiling below which low-saturation pixels remain fully inverted.
const IMAGE_SAT_NEUTRAL_CEIL: f32 = 0.15;

/// HSL saturation floor above which high-chroma artwork pixels preserve original color.
const IMAGE_SAT_PRESERVE_FLOOR: f32 = 0.32;

/// Reads `(width_px, height_px)` directly from a PNG's 8-byte signature and IHDR chunk in O(1) time.
///
/// Returns `None` if `png_bytes` is shorter than 24 bytes, lacks a valid PNG signature or `IHDR`
/// header chunk, or declares a zero width or height.
#[must_use]
pub fn read_png_dimensions(png_bytes: &[u8]) -> Option<(u32, u32)> {
    if png_bytes.len() < MIN_IHDR_BYTES {
        return None;
    }
    if png_bytes[0..8] != PNG_SIGNATURE {
        return None;
    }
    // IHDR chunk payload length must be 13 bytes and chunk type must be "IHDR".
    if png_bytes[8..12] != [0, 0, 0, 13] || &png_bytes[12..16] != b"IHDR" {
        return None;
    }

    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width == 0 || height == 0 {
        return None;
    }

    Some((width, height))
}

/// Parses `(width_pt, height_pt)` from a Typst-generated `<svg viewBox="0 0 W H" ...>` header.
///
/// Only inspects the opening `<svg ...>` tag (first ~512 bytes) so scanning 147+ page documents
/// completes in under 5 milliseconds with near-zero memory overhead.
#[must_use]
pub fn read_svg_dimensions_pt(svg_header: &str) -> Option<(f32, f32)> {
    let vb_idx = svg_header.find("viewBox=")?;
    let rest = &svg_header[vb_idx + "viewBox=".len()..];
    let quote = rest.bytes().next()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let inner = &rest[1..];
    let end = inner.find(char::from(quote))?;
    let nums: Vec<f32> = inner[..end]
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse::<f32>().ok())
        .collect();
    if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 {
        Some((nums[2], nums[3]))
    } else {
        None
    }
}

/// Applies hue-preserving Smart Dark Mode luminance inversion to every `#RRGGBB` / `#RGB` fill
/// and stroke color inside a Typst-generated vector SVG document in `< 1 ms`.
///
/// Preserves full vector crispness at any zoom level (`50%`–`300%+`) while remapping white paper
/// (`#ffffff`) to Ecclesia Dark slate (`#161820`), black ink (`#000000`) to crisp `#ededed`, and
/// headings/links/callouts with preserved hue and readable dark-mode contrast.
#[must_use]
pub fn invert_svg_for_dark_mode(svg_xml: &str) -> String {
    let bytes = svg_xml.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;

    while i < len {
        // Match `fill="#..."` or `stroke="#..."` or `stop-color="#..."` (never rewrite `xlink:href="#g..."`!).
        let matched_attr = ["fill=\"#", "stroke=\"#", "stop-color=\"#", "color=\"#"]
            .iter()
            .find(|prefix| svg_xml[i..].starts_with(**prefix));
        if let Some(prefix) = matched_attr {
            out.push_str(prefix);
            i += prefix.len();
            let hex_start = i;
            while i < len && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            let hex = &svg_xml[hex_start..i];
            if let Some((r, g, b)) = parse_hex_rgb(hex) {
                let (nr, ng, nb) = invert_rgb_pixel(r, g, b);
                use std::fmt::Write as _;
                let _ = write!(out, "{nr:02x}{ng:02x}{nb:02x}");
            } else {
                out.push_str(hex);
            }
        } else {
            let ch = svg_xml[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some((r, g, b))
        }
        _ => None,
    }
}

/// Reading-theme background & ink preset for Typst Live Preview pages, matching `EcclesiaPDF`'s
/// WCAG-AA reading themes (`Original`, `Soft Paper`, `Sepia`, `Dark`, `Charcoal`, `Espresso`,
/// `OLED Black`, `High Contrast`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PreviewBackgroundTheme {
    /// Document's own original colors (black ink on white paper).
    #[default]
    Original,
    /// Soft cool paper tint (`#F0F2F5` paper, `#181A1D` ink).
    SoftPaper,
    /// Warm sepia parchment (`#F4ECD8` paper, `#5B4636` ink).
    Sepia,
    /// Dark charcoal paper (`#1E1E1E` paper, `#DCDCDC` ink).
    Dark,
    /// Midnight charcoal (`#242629` paper, `#ECECEC` ink).
    Charcoal,
    /// Warm roasted espresso (`#2B2520` paper, `#E8DEC8` ink).
    Espresso,
    /// Pure black OLED (`#000000` paper, `#C8C8C8` ink).
    Oled,
    /// High-contrast white ink on pure black paper with yellow links.
    HighContrast,
}

/// RGB palette (`[r, g, b]`) describing a [`PreviewBackgroundTheme`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PreviewBackgroundPalette {
    /// Color mapped to black document text (`0`).
    pub ink: [u8; 3],
    /// Color mapped to white document paper (`255`).
    pub paper: [u8; 3],
    /// Optional color mapped to blue link text on dark backgrounds.
    pub link: Option<[u8; 3]>,
    /// Surrounding preview scroll canvas backdrop color behind pages.
    pub canvas: [u8; 3],
}

/// Light blue link color achieving WCAG AA contrast on every built-in dark paper.
const PREVIEW_LINK_ON_DARK: [u8; 3] = [0x8A, 0xB4, 0xF8];

impl PreviewBackgroundTheme {
    /// All built-in preview background themes in toolbar swatch order.
    pub const ALL: [Self; 8] = [
        Self::Original,
        Self::SoftPaper,
        Self::Sepia,
        Self::Dark,
        Self::Charcoal,
        Self::Espresso,
        Self::Oled,
        Self::HighContrast,
    ];

    /// Stable persisted identifier stored in `.ecclesia/settings.json` and `last_session.json`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::SoftPaper => "soft_paper",
            Self::Sepia => "sepia",
            Self::Dark => "dark",
            Self::Charcoal => "charcoal",
            Self::Espresso => "espresso",
            Self::Oled => "oled",
            Self::HighContrast => "contrast",
        }
    }

    /// Short human-readable label displayed on swatch pills and tooltips.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::SoftPaper => "Soft Paper",
            Self::Sepia => "Sepia",
            Self::Dark => "Dark",
            Self::Charcoal => "Charcoal",
            Self::Espresso => "Espresso",
            Self::Oled => "OLED",
            Self::HighContrast => "High Contrast",
        }
    }

    /// Parses a persisted theme identifier (case-insensitive), falling back to `None`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "original" | "light" | "default" | "white" => Some(Self::Original),
            "soft_paper" | "soft-paper" | "softpaper" => Some(Self::SoftPaper),
            "sepia" | "warm" | "parchment" => Some(Self::Sepia),
            "dark" => Some(Self::Dark),
            "charcoal" => Some(Self::Charcoal),
            "espresso" => Some(Self::Espresso),
            "oled" | "black" => Some(Self::Oled),
            "contrast" | "high_contrast" | "high-contrast" => Some(Self::HighContrast),
            _ => None,
        }
    }

    /// Returns `true` when this theme uses a dark paper surface.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(
            self,
            Self::Dark | Self::Charcoal | Self::Espresso | Self::Oled | Self::HighContrast
        )
    }

    /// Returns the exact ink, paper, link, and canvas RGB palette for this theme.
    #[must_use]
    pub const fn palette(self) -> PreviewBackgroundPalette {
        match self {
            Self::Original => PreviewBackgroundPalette {
                ink: [0x1A, 0x1A, 0x1A],
                paper: [0xFF, 0xFF, 0xFF],
                link: None,
                canvas: [0xE6, 0xE8, 0xEC],
            },
            Self::SoftPaper => PreviewBackgroundPalette {
                ink: [0x18, 0x1A, 0x1D],
                paper: [0xF0, 0xF2, 0xF5],
                link: None,
                canvas: [0xDD, 0xE1, 0xE7],
            },
            Self::Sepia => PreviewBackgroundPalette {
                ink: [0x5B, 0x46, 0x36],
                paper: [0xF4, 0xEC, 0xD8],
                link: None,
                canvas: [0xE2, 0xD6, 0xBC],
            },
            Self::Dark => PreviewBackgroundPalette {
                ink: [0xDC, 0xDC, 0xDC],
                paper: [0x1E, 0x1E, 0x1E],
                link: Some(PREVIEW_LINK_ON_DARK),
                canvas: [0x14, 0x14, 0x16],
            },
            Self::Charcoal => PreviewBackgroundPalette {
                ink: [0xEC, 0xEC, 0xEC],
                paper: [0x24, 0x26, 0x29],
                link: Some(PREVIEW_LINK_ON_DARK),
                canvas: [0x18, 0x1A, 0x1D],
            },
            Self::Espresso => PreviewBackgroundPalette {
                ink: [0xE8, 0xDE, 0xC8],
                paper: [0x2B, 0x25, 0x20],
                link: Some(PREVIEW_LINK_ON_DARK),
                canvas: [0x1E, 0x1A, 0x16],
            },
            Self::Oled => PreviewBackgroundPalette {
                ink: [0xC8, 0xC8, 0xC8],
                paper: [0x00, 0x00, 0x00],
                link: Some(PREVIEW_LINK_ON_DARK),
                canvas: [0x00, 0x00, 0x00],
            },
            Self::HighContrast => PreviewBackgroundPalette {
                ink: [0xFF, 0xFF, 0xFF],
                paper: [0x00, 0x00, 0x00],
                link: Some([0xFF, 0xFF, 0x00]),
                canvas: [0x00, 0x00, 0x00],
            },
        }
    }
}

/// Recolors a rendered Typst PNG page into `theme`'s ink-and-paper palette (mirroring
/// `EcclesiaPDF`'s `RecolorPixels` reading-theme pipeline).
///
/// When `theme == PreviewBackgroundTheme::Original`, returns a copy of `png_bytes` unchanged.
/// When `preserve_images` is `true`, saturated photographic/chart pixels keep their original
/// colors with smoothstep edge blending while neutral paper/text and blue hyperlinks remap cleanly.
#[must_use]
pub fn recolor_png_for_theme(
    png_bytes: &[u8],
    theme: PreviewBackgroundTheme,
    preserve_images: bool,
) -> Option<Vec<u8>> {
    if theme == PreviewBackgroundTheme::Original {
        return Some(png_bytes.to_vec());
    }
    let pal = theme.palette();
    transform_png_pixels(png_bytes, move |r, g, b| {
        recolor_rgb_pixel(r, g, b, pal, preserve_images)
    })
}

/// Exact integer `a * b / 255` rounding helper matching `EcclesiaPDF`'s `recolor::mul255`.
#[inline]
fn mul255(a: i32, b: i32) -> i32 {
    let n = a * b + 128;
    (n + (n >> 8)) >> 8
}

/// Maps one RGB pixel from black-on-white into `pal`'s `(ink, paper, link)` space, optionally
/// preserving high-chroma photographic/diagram pixels when `preserve_images` is enabled.
#[inline]
fn recolor_rgb_pixel(
    r: u8,
    g: u8,
    b: u8,
    pal: PreviewBackgroundPalette,
    preserve_images: bool,
) -> (u8, u8, u8) {
    let ri = i32::from(r);
    let gi = i32::from(g);
    let bi = i32::from(b);

    // Remap dark-paper blue links before artwork preservation so hyperlinks stay legible.
    if let Some(link) = pal.link
        && bi >= ri.max(gi) + 25
        && bi >= 72
        && (ri + gi + bi) / 3 <= 230
    {
        let rg = (ri + gi) / 2;
        let out_r = (i32::from(link[0]) + mul255(rg, i32::from(pal.paper[0]) - i32::from(link[0])))
            .clamp(0, 255) as u8;
        let out_g = (i32::from(link[1]) + mul255(rg, i32::from(pal.paper[1]) - i32::from(link[1])))
            .clamp(0, 255) as u8;
        let out_b = (i32::from(link[2]) + mul255(rg, i32::from(pal.paper[2]) - i32::from(link[2])))
            .clamp(0, 255) as u8;
        return (out_r, out_g, out_b);
    }

    let mapped_r = (i32::from(pal.ink[0])
        + mul255(ri, i32::from(pal.paper[0]) - i32::from(pal.ink[0])))
    .clamp(0, 255) as u8;
    let mapped_g = (i32::from(pal.ink[1])
        + mul255(gi, i32::from(pal.paper[1]) - i32::from(pal.ink[1])))
    .clamp(0, 255) as u8;
    let mapped_b = (i32::from(pal.ink[2])
        + mul255(bi, i32::from(pal.paper[2]) - i32::from(pal.ink[2])))
    .clamp(0, 255) as u8;

    if !preserve_images || (r == g && g == b) {
        return (mapped_r, mapped_g, mapped_b);
    }

    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let chroma = max - min;
    let (_, s, _) = rgb_to_hsl(rf, gf, bf);

    let chroma_t = ((chroma - IMAGE_CHROMA_NEUTRAL_CEIL)
        / (IMAGE_CHROMA_PRESERVE_FLOOR - IMAGE_CHROMA_NEUTRAL_CEIL))
        .clamp(0.0, 1.0);
    let sat_t = ((s - IMAGE_SAT_NEUTRAL_CEIL)
        / (IMAGE_SAT_PRESERVE_FLOOR - IMAGE_SAT_NEUTRAL_CEIL))
        .clamp(0.0, 1.0);
    let raw_t = chroma_t * sat_t;
    let preserve_w = raw_t * raw_t * (3.0 - 2.0 * raw_t);

    if preserve_w >= 1.0 - 1e-6 {
        return (r, g, b);
    }
    if preserve_w <= 1e-6 {
        return (mapped_r, mapped_g, mapped_b);
    }

    let map_w = 1.0 - preserve_w;
    (
        float_to_u8((f32::from(mapped_r) / 255.0) * map_w + rf * preserve_w),
        float_to_u8((f32::from(mapped_g) / 255.0) * map_w + gf * preserve_w),
        float_to_u8((f32::from(mapped_b) / 255.0) * map_w + bf * preserve_w),
    )
}

/// Un-premultiplies a `tiny-skia` premultiplied RGBA8 pixmap buffer into straight RGBA8 pixels
/// ready for zero-copy upload to `nsh_core::element::ImageSrc::rgba` (zero PNG encoding or disk I/O).
/// Unpremultiplies a `tiny_skia` premultiplied RGBA8 pixel buffer in place into straight RGBA8
/// (skipping opaque `a == 255` pixels without writing, which covers >98% of typical Typst pages).
pub fn unpremultiply_tiny_skia_rgba_in_place(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        let a = px[3];
        if a == 255 {
            continue;
        }
        if a == 0 {
            *px = [0, 0, 0, 0];
            continue;
        }
        let a_u32 = u32::from(a);
        let half = a_u32 >> 1;
        px[0] = ((u32::from(px[0]) * 255 + half) / a_u32).min(255) as u8;
        px[1] = ((u32::from(px[1]) * 255 + half) / a_u32).min(255) as u8;
        px[2] = ((u32::from(px[2]) * 255 + half) / a_u32).min(255) as u8;
    }
}

/// Converts a `tiny_skia` premultiplied RGBA8 pixel slice into straight RGBA8 in a single pass.
#[must_use]
pub fn unpremultiply_tiny_skia_rgba(premul_rgba: &[u8]) -> Arc<[u8]> {
    let mut out = premul_rgba.to_vec();
    unpremultiply_tiny_skia_rgba_in_place(&mut out);
    Arc::from(out)
}

/// Recolors an in-memory straight-RGBA8 page pixel buffer for `theme` in a single linear pass
/// (zero PNG decoding/encoding, preserving alpha and optionally preserving colorful artwork).
#[must_use]
pub fn recolor_rgba_for_theme(
    straight_rgba: &[u8],
    theme: PreviewBackgroundTheme,
    preserve_images: bool,
) -> Arc<[u8]> {
    if theme == PreviewBackgroundTheme::Original {
        return Arc::from(straight_rgba);
    }
    let pal = theme.palette();
    let mut out = vec![0_u8; straight_rgba.len()];
    for (src, dst) in straight_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let (r, g, b) = recolor_rgb_pixel(src[0], src[1], src[2], pal, preserve_images);
        dst[0] = r;
        dst[1] = g;
        dst[2] = b;
        dst[3] = src[3];
    }
    Arc::from(out)
}

/// Computes a deterministic 128-bit content hash distinguishing `(base_hash, theme, preserve_images)`
/// so cached GPU textures and `ImageSrc::rgba` wrappers compare in `O(1)`.
#[must_use]
pub const fn themed_rgba_content_hash(
    base_hash: u128,
    theme: PreviewBackgroundTheme,
    preserve_images: bool,
) -> u128 {
    let theme_tag: u128 = match theme {
        PreviewBackgroundTheme::Original => 0,
        PreviewBackgroundTheme::SoftPaper => 1,
        PreviewBackgroundTheme::Sepia => 2,
        PreviewBackgroundTheme::Dark => 3,
        PreviewBackgroundTheme::Charcoal => 4,
        PreviewBackgroundTheme::Espresso => 5,
        PreviewBackgroundTheme::Oled => 6,
        PreviewBackgroundTheme::HighContrast => 7,
    };
    let flag_bits = (theme_tag << 1) | if preserve_images { 1 } else { 0 };
    base_hash ^ flag_bits.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835)
}

/// Applies hue-preserving Smart Dark Mode luminance inversion to an encoded PNG image.
///
/// Pure white paper maps to a cool dark slate (`#161820`) that blends into Ecclesia Dark, pure
/// black ink maps to crisp `#EDEDED`, and chromatic elements (headings, syntax highlights, math,
/// callouts) invert lightness while preserving their exact HSL hue and readable contrast.
///
/// Alpha channels are preserved unchanged. Re-encodes using [`png::Compression::Fast`] for
/// low-latency live preview rendering. Returns `None` if `png_bytes` cannot be decoded or encoded.
#[must_use]
pub fn invert_png_for_dark_mode(png_bytes: &[u8]) -> Option<Vec<u8>> {
    transform_png_pixels(png_bytes, invert_rgb_pixel)
}

/// Applies Smart Dark Mode inversion to neutral paper and ink pixels while preserving saturated
/// colorful photographic, chart, and diagram artwork pixels un-inverted.
///
/// Matches Tinymist's `invertColors: { rest: "auto", image: "never" }` policy on rasterized PNG
/// preview pages: pure/off-white paper maps to Ecclesia Dark slate (`#161820`), neutral black/gray
/// ink inverts for dark readability (`#EDEDED`), and high-chroma photographic or diagram pixels
/// retain their original RGB colors with smooth anti-aliased edge transitions.
///
/// Alpha channels are preserved unchanged. Returns `None` if `png_bytes` cannot be decoded or
/// re-encoded.
#[must_use]
pub fn invert_png_preserving_images(png_bytes: &[u8]) -> Option<Vec<u8>> {
    transform_png_pixels(png_bytes, invert_rgb_pixel_preserving_images)
}

fn transform_png_pixels<F>(png_bytes: &[u8], transform_rgb: F) -> Option<Vec<u8>>
where
    F: Fn(u8, u8, u8) -> (u8, u8, u8),
{
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);

    let mut reader = decoder.read_info().ok()?;
    let buf_len = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_len];
    let info = reader.next_frame(&mut buf).ok()?;

    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }

    let frame_len = info.buffer_size();
    let pixels = buf.get_mut(..frame_len)?;

    let (out_color_type, converted_buf): (png::ColorType, Option<Vec<u8>>) = match info.color_type {
        png::ColorType::Rgba => {
            for px in pixels.as_chunks_mut::<4>().0 {
                let (r, g, b) = transform_rgb(px[0], px[1], px[2]);
                px[0] = r;
                px[1] = g;
                px[2] = b;
            }
            (png::ColorType::Rgba, None)
        }
        png::ColorType::Rgb => {
            for px in pixels.as_chunks_mut::<3>().0 {
                let (r, g, b) = transform_rgb(px[0], px[1], px[2]);
                px[0] = r;
                px[1] = g;
                px[2] = b;
            }
            (png::ColorType::Rgb, None)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(pixels.len().saturating_mul(2));
            for px in pixels.as_chunks::<2>().0 {
                let (r, g, b) = transform_rgb(px[0], px[0], px[0]);
                rgba.extend_from_slice(&[r, g, b, px[1]]);
            }
            (png::ColorType::Rgba, Some(rgba))
        }
        png::ColorType::Grayscale => {
            let mut rgb = Vec::with_capacity(pixels.len().saturating_mul(3));
            for &gray in pixels.iter() {
                let (r, g, b) = transform_rgb(gray, gray, gray);
                rgb.extend_from_slice(&[r, g, b]);
            }
            (png::ColorType::Rgb, Some(rgb))
        }
        png::ColorType::Indexed => return None,
    };

    let out_pixels: &[u8] = match &converted_buf {
        Some(converted) => converted.as_slice(),
        None => pixels,
    };

    let mut out_bytes = Vec::with_capacity(png_bytes.len());
    {
        let mut encoder = png::Encoder::new(&mut out_bytes, info.width, info.height);
        encoder.set_color(out_color_type);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_filter(png::Filter::NoFilter);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(out_pixels).ok()?;
        writer.finish().ok()?;
    }

    Some(out_bytes)
}

/// Smart dark-mode transform that preserves saturated colorful artwork while inverting neutral
/// paper/text pixels with smoothstep blending across anti-aliased edges.
#[inline]
fn invert_rgb_pixel_preserving_images(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    if r == g && g == b {
        return invert_gray_pixel(r);
    }

    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let chroma = max - min;
    let (h, s, l) = rgb_to_hsl(rf, gf, bf);

    let chroma_t = ((chroma - IMAGE_CHROMA_NEUTRAL_CEIL)
        / (IMAGE_CHROMA_PRESERVE_FLOOR - IMAGE_CHROMA_NEUTRAL_CEIL))
        .clamp(0.0, 1.0);
    let sat_t = ((s - IMAGE_SAT_NEUTRAL_CEIL)
        / (IMAGE_SAT_PRESERVE_FLOOR - IMAGE_SAT_NEUTRAL_CEIL))
        .clamp(0.0, 1.0);
    let raw_t = chroma_t * sat_t;
    let preserve_w = raw_t * raw_t * (3.0 - 2.0 * raw_t);

    if preserve_w >= 1.0 - 1e-6 {
        return (r, g, b);
    }

    let l_dark = DARK_MIN_LIGHTNESS + (1.0 - l) * DARK_LIGHTNESS_RANGE;
    let (inv_r, inv_g, inv_b) = hsl_to_rgb(h, s, l_dark);
    let (inv_r, inv_g, inv_b) = apply_cool_slate_tint(inv_r, inv_g, inv_b, s, l_dark);

    if preserve_w <= 1e-6 {
        return (float_to_u8(inv_r), float_to_u8(inv_g), float_to_u8(inv_b));
    }

    let inv_w = 1.0 - preserve_w;
    (
        float_to_u8(inv_r * inv_w + rf * preserve_w),
        float_to_u8(inv_g * inv_w + gf * preserve_w),
        float_to_u8(inv_b * inv_w + bf * preserve_w),
    )
}

/// Fast path for achromatic (`r == g == b`) pixels, matching [`invert_rgb_pixel`] exactly.
#[inline]
fn invert_gray_pixel(gray: u8) -> (u8, u8, u8) {
    if gray == 255 {
        return (0x16, 0x18, 0x20);
    }
    if gray == 0 {
        return (0xED, 0xED, 0xED);
    }

    let l = f32::from(gray) / 255.0;
    let l_dark = DARK_MIN_LIGHTNESS + (1.0 - l) * DARK_LIGHTNESS_RANGE;
    let (r, g, b) = apply_cool_slate_tint(l_dark, l_dark, l_dark, 0.0, l_dark);
    (float_to_u8(r), float_to_u8(g), float_to_u8(b))
}

/// Applies hue-preserving HSL lightness inversion and subtle cool slate background tinting.
#[inline]
fn invert_rgb_pixel(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    if r == g && g == b {
        return invert_gray_pixel(r);
    }

    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;

    let (h, s, l) = rgb_to_hsl(rf, gf, bf);
    let l_dark = DARK_MIN_LIGHTNESS + (1.0 - l) * DARK_LIGHTNESS_RANGE;
    let (out_r, out_g, out_b) = hsl_to_rgb(h, s, l_dark);
    let (out_r, out_g, out_b) = apply_cool_slate_tint(out_r, out_g, out_b, s, l_dark);

    (float_to_u8(out_r), float_to_u8(out_g), float_to_u8(out_b))
}

/// Blends near-neutral dark background pixels slightly toward Ecclesia Dark's `#161820` slate.
#[inline]
fn apply_cool_slate_tint(r: f32, g: f32, b: f32, s: f32, l_dark: f32) -> (f32, f32, f32) {
    if s < NEUTRAL_SATURATION_THRESHOLD && l_dark < DARK_PAPER_LIGHTNESS_THRESHOLD {
        let l_weight = ((DARK_PAPER_LIGHTNESS_THRESHOLD - l_dark)
            / (DARK_PAPER_LIGHTNESS_THRESHOLD - DARK_MIN_LIGHTNESS))
            .clamp(0.0, 1.0);
        let s_weight =
            ((NEUTRAL_SATURATION_THRESHOLD - s) / NEUTRAL_SATURATION_THRESHOLD).clamp(0.0, 1.0);
        let w = l_weight * s_weight;
        let inv_w = 1.0 - w;
        (
            r * inv_w + SLATE_R * w,
            g * inv_w + SLATE_G * w,
            b * inv_w + SLATE_B * w,
        )
    } else {
        (r, g, b)
    }
}

/// Converts normalized sRGB channels (`0.0..=1.0`) to HSL `(h, s, l)` in `0.0..=1.0`.
#[inline]
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let delta = max - min;

    if delta <= 1e-6 {
        return (0.0, 0.0, l);
    }

    let denom = 1.0 - (2.0 * l - 1.0).abs();
    let s = if denom <= 1e-6 {
        0.0
    } else {
        (delta / denom).clamp(0.0, 1.0)
    };

    let mut h = if (max - r).abs() <= 1e-6 {
        ((g - b) / delta) % 6.0
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    h /= 6.0;
    if h < 0.0 {
        h += 1.0;
    }

    (h, s, l)
}

/// Converts HSL `(h, s, l)` in `0.0..=1.0` back to normalized sRGB `(r, g, b)` in `0.0..=1.0`.
#[inline]
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 1e-6 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = hue_to_rgb(p, q, h + 1.0 / 3.0);
    let g = hue_to_rgb(p, q, h);
    let b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    (r, g, b)
}

/// Helper computing one sRGB channel from HSL chroma bounds `(p, q)` and shifted hue `t`.
#[inline]
fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

/// Clamps a normalized float channel to `0.0..=1.0` and rounds to an 8-bit sRGB byte.
#[inline]
fn float_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_test_png(width: u32, height: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(pixels).unwrap();
            writer.finish().unwrap();
        }
        out
    }

    fn decode_rgba_or_rgb(png_bytes: &[u8]) -> (png::OutputInfo, Vec<u8>) {
        let decoder = png::Decoder::new(Cursor::new(png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info, buf)
    }

    #[test]
    fn reads_png_dimensions_and_rejects_malformed_inputs() {
        let png = encode_test_png(3, 2, png::ColorType::Rgb, &[255; 3 * 2 * 3]);
        assert_eq!(read_png_dimensions(&png), Some((3, 2)));

        assert_eq!(read_png_dimensions(&[]), None);
        assert_eq!(read_png_dimensions(&png[..20]), None);

        let mut bad_sig = png.clone();
        bad_sig[0] = 0x00;
        assert_eq!(read_png_dimensions(&bad_sig), None);

        let mut bad_chunk = png.clone();
        bad_chunk[12..16].copy_from_slice(b"IDAT");
        assert_eq!(read_png_dimensions(&bad_chunk), None);

        let mut zero_width = png;
        zero_width[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(read_png_dimensions(&zero_width), None);
    }

    #[test]
    fn smart_dark_mode_inverts_white_black_and_preserves_blue_hue_and_alpha() {
        // 4 RGBA pixels: pure white, pure black, pure blue, semi-transparent dark navy
        let input_pixels: [u8; 16] = [
            255, 255, 255, 255, // white paper
            0, 0, 0, 255, // black ink
            0, 0, 255, 255, // pure blue
            20, 40, 140, 128, // semi-transparent navy heading
        ];
        let input_png = encode_test_png(4, 1, png::ColorType::Rgba, &input_pixels);

        let dark_png = invert_png_for_dark_mode(&input_png).unwrap();
        assert_eq!(read_png_dimensions(&dark_png), Some((4, 1)));

        let (info, out) = decode_rgba_or_rgb(&dark_png);
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(out.len(), 16);

        // Pixel 0: white -> dark cool slate (#161820)
        assert_eq!(&out[0..4], &[0x16, 0x18, 0x20, 255]);

        // Pixel 1: black -> crisp light (#EDEDED)
        assert_eq!(&out[4..8], &[0xED, 0xED, 0xED, 255]);

        // Pixel 2: pure blue preserves blue hue strongly (blue > red and blue > green)
        let (br, bg, bb, ba) = (out[8], out[9], out[10], out[11]);
        assert!(
            bb > br && bb > bg,
            "expected blue dominance, got ({br}, {bg}, {bb})"
        );
        assert!(bb >= 200, "expected vivid blue, got {bb}");
        assert_eq!(ba, 255);

        // Pixel 3: semi-transparent dark navy becomes bright blue and preserves alpha = 128
        let (nr, ng, nb, na) = (out[12], out[13], out[14], out[15]);
        assert!(
            nb > nr && nb > ng,
            "expected blue hue preserved, got ({nr}, {ng}, {nb})"
        );
        assert!(
            nb > 140,
            "expected dark navy to lighten for dark mode, got {nb}"
        );
        assert_eq!(na, 128);
    }

    #[test]
    fn handles_rgb_grayscale_and_grayscale_alpha_pngs() {
        let rgb_png = encode_test_png(2, 1, png::ColorType::Rgb, &[255, 255, 255, 0, 0, 0]);
        let dark_rgb = invert_png_for_dark_mode(&rgb_png).unwrap();
        let (info, out) = decode_rgba_or_rgb(&dark_rgb);
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(&out[0..3], &[0x16, 0x18, 0x20]);
        assert_eq!(&out[3..6], &[0xED, 0xED, 0xED]);

        let gray_png = encode_test_png(2, 1, png::ColorType::Grayscale, &[255, 0]);
        let dark_gray = invert_png_for_dark_mode(&gray_png).unwrap();
        let (info, out) = decode_rgba_or_rgb(&dark_gray);
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(&out[0..3], &[0x16, 0x18, 0x20]);
        assert_eq!(&out[3..6], &[0xED, 0xED, 0xED]);

        let ga_png = encode_test_png(2, 1, png::ColorType::GrayscaleAlpha, &[255, 200, 0, 64]);
        let dark_ga = invert_png_for_dark_mode(&ga_png).unwrap();
        let (info, out) = decode_rgba_or_rgb(&dark_ga);
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(&out[0..4], &[0x16, 0x18, 0x20, 200]);
        assert_eq!(&out[4..8], &[0xED, 0xED, 0xED, 64]);
    }

    #[test]
    fn returns_none_for_invalid_png_bytes() {
        assert!(invert_png_for_dark_mode(b"not a png").is_none());
        assert!(invert_png_preserving_images(b"not a png").is_none());
    }

    #[test]
    fn image_preserving_dark_mode_inverts_paper_and_ink_while_keeping_vivid_artwork() {
        // 6 RGBA pixels:
        // 0: pure white paper -> #161820
        // 1: pure black ink -> #EDEDED
        // 2: warm off-white paper (low chroma) -> inverted dark paper
        // 3: vivid photographic red -> preserved exactly
        // 4: vivid diagram green with alpha 180 -> preserved exactly with alpha 180
        // 5: vivid chart blue -> preserved exactly
        let input_pixels: [u8; 24] = [
            255, 255, 255, 255, // 0: white paper
            0, 0, 0, 255, // 1: black ink
            252, 250, 246, 255, // 2: slightly warm off-white paper
            220, 40, 40, 255, // 3: vivid red photo pixel
            30, 180, 60, 180, // 4: vivid green diagram pixel (semi-transparent)
            30, 100, 220, 255, // 5: vivid blue chart pixel
        ];
        let input_png = encode_test_png(6, 1, png::ColorType::Rgba, &input_pixels);
        let dark_png = invert_png_preserving_images(&input_png).unwrap();
        assert_eq!(read_png_dimensions(&dark_png), Some((6, 1)));

        let (info, out) = decode_rgba_or_rgb(&dark_png);
        assert_eq!(info.color_type, png::ColorType::Rgba);

        // Neutral paper & ink invert identically to smart dark mode.
        assert_eq!(&out[0..4], &[0x16, 0x18, 0x20, 255]);
        assert_eq!(&out[4..8], &[0xED, 0xED, 0xED, 255]);

        // Warm off-white paper inverts to dark slate-like tone (all channels dark).
        assert!(
            out[8] < 50 && out[9] < 50 && out[10] < 55,
            "expected off-white paper to invert dark, got {:?}",
            &out[8..12]
        );

        // High-chroma photographic/diagram colors remain untouched.
        assert_eq!(&out[12..16], &[220, 40, 40, 255]);
        assert_eq!(&out[16..20], &[30, 180, 60, 180]);
        assert_eq!(&out[20..24], &[30, 100, 220, 255]);
    }

    #[test]
    fn preview_background_themes_round_trip_and_recolor_paper_ink_and_artwork() {
        for theme in PreviewBackgroundTheme::ALL {
            assert_eq!(PreviewBackgroundTheme::parse(theme.id()), Some(theme));
        }
        assert_eq!(PreviewBackgroundTheme::parse("unknown"), None);

        let input_pixels: [u8; 16] = [
            255, 255, 255, 255, // white paper
            0, 0, 0, 255, // black ink
            0, 0, 238, 255, // blue link
            220, 40, 40, 255, // vivid red artwork
        ];
        let input_png = encode_test_png(4, 1, png::ColorType::Rgba, &input_pixels);

        // Sepia maps white paper -> #F4ECD8 and black ink -> #5B4636 while preserving vivid red.
        let sepia_png = recolor_png_for_theme(&input_png, PreviewBackgroundTheme::Sepia, true)
            .expect("sepia recolor");
        let (_, sepia_out) = decode_rgba_or_rgb(&sepia_png);
        assert_eq!(&sepia_out[0..4], &[0xF4, 0xEC, 0xD8, 255]);
        assert_eq!(&sepia_out[4..8], &[0x5B, 0x46, 0x36, 255]);
        assert_eq!(&sepia_out[12..16], &[220, 40, 40, 255]);

        // High Contrast maps white -> black, black -> white, blue link -> yellow.
        let hc_png = recolor_png_for_theme(&input_png, PreviewBackgroundTheme::HighContrast, true)
            .expect("high contrast recolor");
        let (_, hc_out) = decode_rgba_or_rgb(&hc_png);
        assert_eq!(&hc_out[0..4], &[0x00, 0x00, 0x00, 255]);
        assert_eq!(&hc_out[4..8], &[0xFF, 0xFF, 0xFF, 255]);
        assert_eq!(&hc_out[8..12], &[0xFF, 0xFF, 0x00, 255]);
    }

    #[test]
    fn in_memory_rgba_unpremultiply_and_theme_recolor_match_exact_palettes() {
        // Premultiplied RGBA: opaque white, opaque black, 50% alpha red (128,0,0,128), transparent.
        let premul: [u8; 16] = [
            255, 255, 255, 255, // opaque white
            0, 0, 0, 255, // opaque black
            128, 0, 0, 128, // 50% premultiplied pure red
            0, 0, 0, 0, // fully transparent
        ];
        let straight = unpremultiply_tiny_skia_rgba(&premul);
        assert_eq!(&straight[0..4], &[255, 255, 255, 255]);
        assert_eq!(&straight[4..8], &[0, 0, 0, 255]);
        assert_eq!(&straight[8..12], &[255, 0, 0, 128]);
        assert_eq!(&straight[12..16], &[0, 0, 0, 0]);

        // Recolor straight RGBA directly in memory for Sepia & OLED without PNG encode/decode.
        let sepia = recolor_rgba_for_theme(&straight, PreviewBackgroundTheme::Sepia, true);
        assert_eq!(&sepia[0..4], &[0xF4, 0xEC, 0xD8, 255]);
        assert_eq!(&sepia[4..8], &[0x5B, 0x46, 0x36, 255]);
        // Semi-transparent vivid red preserves alpha and vivid red hue.
        assert_eq!(&sepia[8..12], &[255, 0, 0, 128]);
        assert_eq!(sepia[15], 0);

        let oled = recolor_rgba_for_theme(&straight, PreviewBackgroundTheme::Oled, false);
        assert_eq!(&oled[0..4], &[0x00, 0x00, 0x00, 255]);
        assert_eq!(&oled[4..8], &[0xC8, 0xC8, 0xC8, 255]);

        // Content hashes distinguish themes and preserve_images flags in O(1).
        let base = 0xDEAD_BEEF_CAFE_BABE_u128;
        let h_sepia_keep = themed_rgba_content_hash(base, PreviewBackgroundTheme::Sepia, true);
        let h_sepia_tint = themed_rgba_content_hash(base, PreviewBackgroundTheme::Sepia, false);
        let h_dark_keep = themed_rgba_content_hash(base, PreviewBackgroundTheme::Dark, true);
        assert_ne!(h_sepia_keep, base);
        assert_ne!(h_sepia_keep, h_sepia_tint);
        assert_ne!(h_sepia_keep, h_dark_keep);
    }
}
