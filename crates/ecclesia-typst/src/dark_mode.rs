//! Fast PNG dimension inspection and hue-preserving Smart Dark Mode inversion for live Typst previews.

use std::io::Cursor;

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
                let (r, g, b) = invert_rgb_pixel(px[0], px[1], px[2]);
                px[0] = r;
                px[1] = g;
                px[2] = b;
            }
            (png::ColorType::Rgba, None)
        }
        png::ColorType::Rgb => {
            for px in pixels.as_chunks_mut::<3>().0 {
                let (r, g, b) = invert_rgb_pixel(px[0], px[1], px[2]);
                px[0] = r;
                px[1] = g;
                px[2] = b;
            }
            (png::ColorType::Rgb, None)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(pixels.len().saturating_mul(2));
            for px in pixels.as_chunks::<2>().0 {
                let (r, g, b) = invert_gray_pixel(px[0]);
                rgba.extend_from_slice(&[r, g, b, px[1]]);
            }
            (png::ColorType::Rgba, Some(rgba))
        }
        png::ColorType::Grayscale => {
            let mut rgb = Vec::with_capacity(pixels.len().saturating_mul(3));
            for &gray in pixels.iter() {
                let (r, g, b) = invert_gray_pixel(gray);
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
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(out_pixels).ok()?;
        writer.finish().ok()?;
    }

    Some(out_bytes)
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
    }
}
