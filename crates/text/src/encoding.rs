//! Encoding & line-ending detection and lossless round-trip engine (`ecclesia-text`, `T5`).

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};

/// Line ending style detected in or requested for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    /// Unix LF (`\n`).
    #[default]
    Lf,
    /// Windows CRLF (`\r\n`).
    CrLf,
    /// Classic Mac CR (`\r`).
    Cr,
}

impl LineEnding {
    /// Short status-bar label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }
}

/// Detected or chosen character encoding for a file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextEncoding {
    /// Underlying WHATWG `encoding_rs` codec.
    pub encoding: &'static Encoding,
    /// Whether a Byte Order Mark (BOM) was present or should be written on save.
    pub has_bom: bool,
}

impl Default for TextEncoding {
    fn default() -> Self {
        Self {
            encoding: UTF_8,
            has_bom: false,
        }
    }
}

impl TextEncoding {
    /// Canonical UTF-8 without BOM.
    pub const UTF8: Self = Self {
        encoding: UTF_8,
        has_bom: false,
    };

    /// UTF-8 with BOM (`EF BB BF`).
    pub const UTF8_BOM: Self = Self {
        encoding: UTF_8,
        has_bom: true,
    };

    /// Human-readable status-bar label (e.g., `"UTF-8"`, `"UTF-8 BOM"`, `"UTF-16LE"`).
    #[must_use]
    pub fn label(self) -> String {
        if self.encoding == UTF_8 && self.has_bom {
            "UTF-8 BOM".to_owned()
        } else {
            self.encoding.name().to_owned()
        }
    }
}

/// Result of decoding raw disk bytes into canonical UTF-8 LF text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    /// Canonical UTF-8 text with `\n` line endings for the internal rope.
    pub text: String,
    /// Detected encoding and BOM state.
    pub encoding: TextEncoding,
    /// Dominant line ending on disk.
    pub eol: LineEnding,
    /// True if mixed line endings were present in the source file.
    pub mixed_eol: bool,
    /// True if replacement characters (`U+FFFD`) were needed during decoding.
    pub had_errors: bool,
}

/// Decodes raw bytes from disk using BOM sniffing, UTF-8 validation, and `chardetng` fallback.
#[must_use]
pub fn decode_bytes(raw: &[u8]) -> DecodedText {
    if let Some((enc, _bom_len)) = Encoding::for_bom(raw) {
        return decode_with_encoding(
            raw,
            TextEncoding {
                encoding: enc,
                has_bom: true,
            },
        );
    }

    if let Ok(utf8) = std::str::from_utf8(raw) {
        return normalize_decoded(utf8.to_owned(), TextEncoding::UTF8, false);
    }

    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(raw, true);
    let guessed = detector.guess(None, true);
    decode_with_encoding(
        raw,
        TextEncoding {
            encoding: guessed,
            has_bom: false,
        },
    )
}

/// Re-decodes raw bytes using an explicitly chosen encoding (mojibake-safe "Reopen with Encoding").
#[must_use]
pub fn decode_with_encoding(raw: &[u8], encoding: TextEncoding) -> DecodedText {
    let payload = if encoding.has_bom {
        strip_matching_bom(raw, encoding.encoding)
    } else {
        raw
    };
    let (decoded, had_errors) = encoding.encoding.decode_without_bom_handling(payload);
    normalize_decoded(decoded.into_owned(), encoding, had_errors)
}

fn strip_matching_bom<'a>(raw: &'a [u8], encoding: &'static Encoding) -> &'a [u8] {
    if encoding == UTF_8 {
        raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw)
    } else if encoding == UTF_16LE {
        raw.strip_prefix(&[0xFF, 0xFE]).unwrap_or(raw)
    } else if encoding == UTF_16BE {
        raw.strip_prefix(&[0xFE, 0xFF]).unwrap_or(raw)
    } else {
        raw
    }
}

/// Encodes canonical UTF-8 LF text back to disk bytes honoring `encoding` (including BOM) and `eol`.
#[must_use]
pub fn encode_text(canonical_lf: &str, encoding: TextEncoding, eol: LineEnding) -> Vec<u8> {
    let with_eol = match eol {
        LineEnding::Lf => std::borrow::Cow::Borrowed(canonical_lf),
        LineEnding::CrLf => std::borrow::Cow::Owned(canonical_lf.replace('\n', "\r\n")),
        LineEnding::Cr => std::borrow::Cow::Owned(canonical_lf.replace('\n', "\r")),
    };

    let mut out = Vec::with_capacity(with_eol.len() + 3);
    if encoding.has_bom {
        if encoding.encoding == UTF_8 {
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        } else if encoding.encoding == UTF_16LE {
            out.extend_from_slice(&[0xFF, 0xFE]);
        } else if encoding.encoding == UTF_16BE {
            out.extend_from_slice(&[0xFE, 0xFF]);
        }
    }

    if encoding.encoding == UTF_16LE {
        for unit in with_eol.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    } else if encoding.encoding == UTF_16BE {
        for unit in with_eol.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
    } else {
        let (encoded, _, _) = encoding.encoding.encode(&with_eol);
        out.extend_from_slice(&encoded);
    }

    out
}

fn normalize_decoded(raw_text: String, encoding: TextEncoding, had_errors: bool) -> DecodedText {
    let mut crlf = 0_usize;
    let mut lf = 0_usize;
    let mut cr = 0_usize;
    let bytes = raw_text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    crlf += 1;
                    i += 2;
                    continue;
                }
                cr += 1;
            }
            b'\n' => lf += 1,
            _ => {}
        }
        i += 1;
    }

    let kinds = usize::from(crlf > 0) + usize::from(lf > 0) + usize::from(cr > 0);
    let mixed_eol = kinds > 1;
    let eol = if crlf >= lf && crlf >= cr && crlf > 0 {
        LineEnding::CrLf
    } else if cr > lf && cr > 0 {
        LineEnding::Cr
    } else {
        LineEnding::Lf
    };

    let text = match (crlf > 0, cr > 0) {
        (false, false) => raw_text,
        (true, false) => raw_text.replace("\r\n", "\n"),
        (false, true) => raw_text.replace('\r', "\n"),
        (true, true) => raw_text.replace("\r\n", "\n").replace('\r', "\n"),
    };

    DecodedText {
        text,
        encoding,
        eol,
        mixed_eol,
        had_errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_utf8_bom_and_crlf() {
        let raw = b"\xEF\xBB\xBFline1\r\nline2\r\n";
        let decoded = decode_bytes(raw);
        assert_eq!(decoded.text, "line1\nline2\n");
        assert_eq!(decoded.encoding, TextEncoding::UTF8_BOM);
        assert_eq!(decoded.eol, LineEnding::CrLf);
        assert!(!decoded.mixed_eol);

        let encoded = encode_text(&decoded.text, decoded.encoding, decoded.eol);
        assert_eq!(encoded, raw);
    }

    #[test]
    fn round_trips_utf16le_with_bom() {
        let enc = TextEncoding {
            encoding: UTF_16LE,
            has_bom: true,
        };
        let bytes = encode_text("hello 世界\nline 2", enc, LineEnding::Lf);
        let decoded = decode_bytes(&bytes);
        assert_eq!(decoded.text, "hello 世界\nline 2");
        assert_eq!(decoded.encoding, enc);
        assert_eq!(decoded.eol, LineEnding::Lf);
    }

    #[test]
    fn decode_with_encoding_strips_matching_bom_when_requested() {
        let raw_utf8 = b"\xEF\xBB\xBFhello\r\nworld";
        let decoded = decode_with_encoding(raw_utf8, TextEncoding::UTF8_BOM);
        assert_eq!(decoded.text, "hello\nworld");
        assert_eq!(decoded.eol, LineEnding::CrLf);
        assert!(!decoded.mixed_eol);

        let raw_utf16be = encode_text(
            "abc",
            TextEncoding {
                encoding: UTF_16BE,
                has_bom: true,
            },
            LineEnding::Lf,
        );
        let decoded_be = decode_with_encoding(
            &raw_utf16be,
            TextEncoding {
                encoding: UTF_16BE,
                has_bom: true,
            },
        );
        assert_eq!(decoded_be.text, "abc");
    }
}
