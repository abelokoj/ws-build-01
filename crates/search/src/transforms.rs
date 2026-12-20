//! Text case transforms, encoders/decoders, cryptographic hashes, offline JWT inspection,
//! and a zero-dependency RFC 8259 JSON formatter/minifier.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum JSON nesting depth accepted by [`format_json`] and [`minify_json`].
const MAX_JSON_DEPTH: usize = 256;

/// Errors produced by text decoding, JWT inspection, or JSON formatting.
#[derive(Debug, Error)]
pub enum TransformError {
    /// Input was not valid Base64 for the requested alphabet/padding mode.
    #[error("invalid base64 input: {0}")]
    InvalidBase64(String),
    /// Input contained a malformed `%XX` percent-encoding escape.
    #[error("invalid percent-encoding: {0}")]
    InvalidPercentEncoding(String),
    /// Input contained non-hexadecimal characters or an odd number of hex digits.
    #[error("invalid hexadecimal input: {0}")]
    InvalidHex(String),
    /// Decoded bytes were not valid UTF-8.
    #[error("decoded bytes are not valid UTF-8: {0}")]
    InvalidUtf8(String),
    /// Input did not match the compact 3-segment JWT structure or contained invalid JSON.
    #[error("invalid JWT: {0}")]
    InvalidJwt(String),
    /// Input failed strict RFC 8259 JSON validation.
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
}

/// Target letter-case or identifier convention for [`transform_case`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CaseKind {
    /// `HELLO WORLD`
    Upper,
    /// `hello world`
    Lower,
    /// `Hello World`
    Title,
    /// `Hello world. Next sentence.`
    Sentence,
    /// `helloWorld`
    Camel,
    /// `HelloWorld`
    Pascal,
    /// `hello_world`
    Snake,
    /// `HELLO_WORLD`
    ScreamingSnake,
    /// `hello-world`
    Kebab,
    /// Swap uppercase and lowercase letters (`HeLLo` -> `hEllO`).
    Invert,
}

/// Base64 alphabet and padding variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Base64Variant {
    /// RFC 4648 standard alphabet (`+`, `/`) with `=` padding.
    #[default]
    Standard,
    /// RFC 4648 URL-safe alphabet (`-`, `_`) with `=` padding (decodes padded or unpadded).
    UrlSafe,
    /// RFC 4648 URL-safe alphabet (`-`, `_`) without `=` padding.
    UrlSafeNoPad,
}

/// Output letter case for hexadecimal encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum HexCase {
    /// Lowercase hex digits (`0-9`, `a-f`).
    #[default]
    Lower,
    /// Uppercase hex digits (`0-9`, `A-F`).
    Upper,
}

/// Digest or checksum algorithm supported by [`compute_hash`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HashAlgo {
    /// BLAKE3 (256-bit, 64 hex characters).
    Blake3,
    /// SHA-256 (256-bit, 64 hex characters).
    Sha256,
    /// SHA-512 (512-bit, 128 hex characters).
    Sha512,
    /// SHA-1 (160-bit, 40 hex characters; legacy integrity/compatibility use).
    Sha1,
    /// MD5 (128-bit, 32 hex characters; legacy checksum/compatibility use).
    Md5,
    /// CRC-32 IEEE (32-bit, 8 hex characters).
    Crc32,
}

/// Decoded contents of a JSON Web Token inspected strictly offline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwtInspection {
    /// Pretty-printed JOSE header JSON.
    pub header_json: String,
    /// Pretty-printed JWT claims payload JSON.
    pub payload_json: String,
    /// Raw Base64URL signature segment (empty for unsecured tokens).
    pub signature_b64: String,
    /// `alg` header claim, when present as a string.
    pub algorithm: Option<String>,
    /// `sub` payload claim, when present as a string.
    pub subject: Option<String>,
    /// `iss` payload claim, when present as a string.
    pub issuer: Option<String>,
    /// `exp` payload claim (Unix timestamp seconds), when present as an integer.
    pub expires_at: Option<i64>,
    /// `iat` payload claim (Unix timestamp seconds), when present as an integer.
    pub issued_at: Option<i64>,
}

/// Converts `input` to the requested [`CaseKind`].
///
/// Identifier conventions (`Camel`, `Pascal`, `Snake`, `ScreamingSnake`, `Kebab`)
/// operate per line so multi-line selections preserve line breaks.
#[must_use]
pub fn transform_case(input: &str, kind: CaseKind) -> String {
    match kind {
        CaseKind::Upper => input.to_uppercase(),
        CaseKind::Lower => input.to_lowercase(),
        CaseKind::Title => to_title_case(input),
        CaseKind::Sentence => to_sentence_case(input),
        CaseKind::Invert => invert_case(input),
        CaseKind::Camel
        | CaseKind::Pascal
        | CaseKind::Snake
        | CaseKind::ScreamingSnake
        | CaseKind::Kebab => transform_identifier_lines(input, kind),
    }
}

fn to_title_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut start_of_word = true;
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            if start_of_word {
                for uc in ch.to_uppercase() {
                    out.push(uc);
                }
                start_of_word = false;
            } else {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        } else {
            out.push(ch);
            start_of_word = true;
        }
    }
    out
}

fn to_sentence_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut capitalize_next = true;
    for ch in input.chars() {
        if ch.is_alphabetic() {
            if capitalize_next {
                for uc in ch.to_uppercase() {
                    out.push(uc);
                }
                capitalize_next = false;
            } else {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        } else {
            out.push(ch);
            if matches!(ch, '.' | '!' | '?' | '\n') {
                capitalize_next = true;
            }
        }
    }
    out
}

fn invert_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_uppercase() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        } else if ch.is_lowercase() {
            for uc in ch.to_uppercase() {
                out.push(uc);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn transform_identifier_lines(input: &str, kind: CaseKind) -> String {
    if !input.contains('\n') {
        return transform_identifier_single(input, kind);
    }
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = input.ends_with('\n');
    let lines: Vec<String> = input
        .lines()
        .map(|line| transform_identifier_single(line, kind))
        .collect();
    let mut out = lines.join(eol);
    if trailing {
        out.push_str(eol);
    }
    out
}

fn split_identifier_words(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();

    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let prev = i.checked_sub(1).and_then(|p| chars.get(p).copied());
        let next = chars.get(i + 1).copied();

        let boundary = if let Some(p) = prev {
            if !p.is_alphanumeric() {
                false
            } else if ch.is_uppercase() && p.is_lowercase() {
                // camelCase -> camel | Case
                true
            } else if ch.is_uppercase() && p.is_uppercase() && next.is_some_and(char::is_lowercase)
            {
                // XMLHttp -> XML | Http
                true
            } else if ch.is_alphabetic() && p.is_ascii_digit() {
                // v2Beta -> v2 | Beta
                true
            } else {
                false
            }
        } else {
            false
        };

        if boundary && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }

    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn capitalize_word(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(word.len());
    for uc in first.to_uppercase() {
        out.push(uc);
    }
    for ch in chars {
        for lc in ch.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

fn transform_identifier_single(input: &str, kind: CaseKind) -> String {
    let words = split_identifier_words(input);
    match kind {
        CaseKind::Camel => {
            let mut out = String::with_capacity(input.len());
            for (idx, word) in words.iter().enumerate() {
                if idx == 0 {
                    out.push_str(&word.to_lowercase());
                } else {
                    out.push_str(&capitalize_word(word));
                }
            }
            out
        }
        CaseKind::Pascal => {
            let mut out = String::with_capacity(input.len());
            for word in &words {
                out.push_str(&capitalize_word(word));
            }
            out
        }
        CaseKind::Snake => words
            .iter()
            .map(|w| w.to_lowercase())
            .collect::<Vec<_>>()
            .join("_"),
        CaseKind::ScreamingSnake => words
            .iter()
            .map(|w| w.to_uppercase())
            .collect::<Vec<_>>()
            .join("_"),
        CaseKind::Kebab => words
            .iter()
            .map(|w| w.to_lowercase())
            .collect::<Vec<_>>()
            .join("-"),
        _ => input.to_owned(),
    }
}

/// Encodes `input` into Base64 using the selected [`Base64Variant`].
#[must_use]
pub fn base64_encode(input: &[u8], variant: Base64Variant) -> String {
    match variant {
        Base64Variant::Standard => STANDARD.encode(input),
        Base64Variant::UrlSafe => URL_SAFE.encode(input),
        Base64Variant::UrlSafeNoPad => URL_SAFE_NO_PAD.encode(input),
    }
}

/// Decodes a Base64 string using the selected [`Base64Variant`].
///
/// Leading and trailing ASCII whitespace is ignored.
///
/// # Errors
///
/// Returns [`TransformError::InvalidBase64`] if the input contains illegal
/// characters or invalid padding.
pub fn base64_decode(input: &str, variant: Base64Variant) -> Result<Vec<u8>, TransformError> {
    let trimmed = input.trim();
    let res = match variant {
        Base64Variant::Standard => STANDARD.decode(trimmed),
        Base64Variant::UrlSafe => URL_SAFE
            .decode(trimmed)
            .or_else(|_| URL_SAFE_NO_PAD.decode(trimmed)),
        Base64Variant::UrlSafeNoPad => URL_SAFE_NO_PAD.decode(trimmed),
    };
    res.map_err(|err| TransformError::InvalidBase64(err.to_string()))
}

/// Percent-encodes `input` according to RFC 3986 unreserved characters.
///
/// Leaves `A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, and `~` unescaped; all other
/// UTF-8 bytes are encoded as `%XX`.
#[must_use]
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Decodes RFC 3986 `%XX` percent-encoded sequences into a UTF-8 string.
///
/// # Errors
///
/// Returns [`TransformError::InvalidPercentEncoding`] on truncated or non-hex
/// `%` escapes, or [`TransformError::InvalidUtf8`] if the decoded bytes are not
/// valid UTF-8.
pub fn url_decode(input: &str) -> Result<String, TransformError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;

    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(TransformError::InvalidPercentEncoding(format!(
                    "truncated percent escape at byte {idx}"
                )));
            }
            let hi = hex_nibble(bytes[idx + 1]).ok_or_else(|| {
                TransformError::InvalidPercentEncoding(format!(
                    "invalid hex digit at byte {}",
                    idx + 1
                ))
            })?;
            let lo = hex_nibble(bytes[idx + 2]).ok_or_else(|| {
                TransformError::InvalidPercentEncoding(format!(
                    "invalid hex digit at byte {}",
                    idx + 2
                ))
            })?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }

    String::from_utf8(out).map_err(|err| TransformError::InvalidUtf8(err.to_string()))
}

/// Escapes HTML special characters (`&`, `<`, `>`, `"`, `'`).
#[must_use]
pub fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Unescapes standard named HTML entities and numeric (`&#DDD;` / `&#xHHH;`) character references.
///
/// Unrecognized entities are preserved verbatim.
#[must_use]
pub fn html_unescape(input: &str) -> String {
    const MAX_ENTITY_BYTES: usize = 16;

    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        let search_limit = after_amp.len().min(MAX_ENTITY_BYTES);
        if let Some(semi) = after_amp.as_bytes()[..search_limit]
            .iter()
            .position(|&b| b == b';')
        {
            let entity = &after_amp[..semi];
            if let Some(decoded) = decode_html_entity(entity) {
                out.push(decoded);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00A0}'),
        _ => {
            let numeric = entity.strip_prefix('#')?;
            let code_point = if let Some(hex) = numeric
                .strip_prefix('x')
                .or_else(|| numeric.strip_prefix('X'))
            {
                if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                u32::from_str_radix(hex, 16).ok()?
            } else {
                if numeric.is_empty() || !numeric.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                numeric.parse::<u32>().ok()?
            };
            char::from_u32(code_point)
        }
    }
}

/// Encodes `input` bytes as a contiguous hexadecimal string.
#[must_use]
pub fn hex_encode(input: &[u8], case: HexCase) -> String {
    let mut out = String::with_capacity(input.len().saturating_mul(2));
    for byte in input {
        match case {
            HexCase::Lower => {
                let _ = write!(out, "{byte:02x}");
            }
            HexCase::Upper => {
                let _ = write!(out, "{byte:02X}");
            }
        }
    }
    out
}

/// Decodes a hexadecimal string into raw bytes, ignoring ASCII whitespace.
///
/// # Errors
///
/// Returns [`TransformError::InvalidHex`] if any non-whitespace character is
/// not a valid hex digit or if the total number of hex digits is odd.
pub fn hex_decode(input: &str) -> Result<Vec<u8>, TransformError> {
    let mut nibbles = Vec::with_capacity(input.len());
    for (idx, byte) in input.bytes().enumerate() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        let nibble = hex_nibble(byte).ok_or_else(|| {
            TransformError::InvalidHex(format!("unexpected byte 0x{byte:02X} at index {idx}"))
        })?;
        nibbles.push(nibble);
    }

    if nibbles.len() % 2 != 0 {
        return Err(TransformError::InvalidHex(format!(
            "odd number of hex digits ({})",
            nibbles.len()
        )));
    }

    let mut out = Vec::with_capacity(nibbles.len() / 2);
    for pair in nibbles.as_chunks::<2>().0 {
        out.push((pair[0] << 4) | pair[1]);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Decodes a compact JWT header and payload completely offline without verifying signatures.
///
/// Accepts an optional leading `"Bearer "` prefix.
///
/// # Errors
///
/// Returns [`TransformError::InvalidJwt`] if the token does not have three
/// dot-separated segments or if either JSON segment cannot be decoded or parsed.
pub fn inspect_jwt_offline(token: &str) -> Result<JwtInspection, TransformError> {
    let trimmed = token.trim();
    let cleaned = if trimmed.len() > 6
        && trimmed.as_bytes()[..6].eq_ignore_ascii_case(b"bearer")
        && trimmed.as_bytes()[6].is_ascii_whitespace()
    {
        trimmed[7..].trim()
    } else {
        trimmed
    };

    let mut parts = cleaned.split('.');
    let header_b64 = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| TransformError::InvalidJwt("missing header segment".to_owned()))?;
    let payload_b64 = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| TransformError::InvalidJwt("missing payload segment".to_owned()))?;
    let signature_b64 = parts
        .next()
        .ok_or_else(|| TransformError::InvalidJwt("missing signature segment".to_owned()))?;
    if parts.next().is_some() {
        return Err(TransformError::InvalidJwt(
            "expected exactly 3 dot-separated segments".to_owned(),
        ));
    }

    let header_bytes = base64_decode(header_b64, Base64Variant::UrlSafe)
        .map_err(|e| TransformError::InvalidJwt(format!("header decode failed: {e}")))?;
    let payload_bytes = base64_decode(payload_b64, Base64Variant::UrlSafe)
        .map_err(|e| TransformError::InvalidJwt(format!("payload decode failed: {e}")))?;

    let header_raw = String::from_utf8(header_bytes)
        .map_err(|e| TransformError::InvalidJwt(format!("header is not UTF-8: {e}")))?;
    let payload_raw = String::from_utf8(payload_bytes)
        .map_err(|e| TransformError::InvalidJwt(format!("payload is not UTF-8: {e}")))?;

    let header_val: serde_json::Value = serde_json::from_str(&header_raw)
        .map_err(|e| TransformError::InvalidJwt(format!("header is not valid JSON: {e}")))?;
    let payload_val: serde_json::Value = serde_json::from_str(&payload_raw)
        .map_err(|e| TransformError::InvalidJwt(format!("payload is not valid JSON: {e}")))?;
    if !header_val.is_object() {
        return Err(TransformError::InvalidJwt(
            "header must be a JSON object".to_owned(),
        ));
    }
    if !payload_val.is_object() {
        return Err(TransformError::InvalidJwt(
            "payload must be a JSON object".to_owned(),
        ));
    }

    let header_json = format_json(&header_raw, 2)
        .map_err(|e| TransformError::InvalidJwt(format!("header JSON format error: {e}")))?;
    let payload_json = format_json(&payload_raw, 2)
        .map_err(|e| TransformError::InvalidJwt(format!("payload JSON format error: {e}")))?;

    Ok(JwtInspection {
        header_json,
        payload_json,
        signature_b64: signature_b64.to_owned(),
        algorithm: header_val
            .get("alg")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        subject: payload_val
            .get("sub")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        issuer: payload_val
            .get("iss")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        expires_at: payload_val.get("exp").and_then(serde_json::Value::as_i64),
        issued_at: payload_val.get("iat").and_then(serde_json::Value::as_i64),
    })
}

/// Computes the lowercase hexadecimal digest or checksum of `bytes`.
#[must_use]
pub fn compute_hash(bytes: &[u8], algo: HashAlgo) -> String {
    match algo {
        HashAlgo::Blake3 => blake3::hash(bytes).to_hex().to_string(),
        HashAlgo::Sha256 => {
            let digest = <sha2::Sha256 as sha2::Digest>::digest(bytes);
            hex_encode(digest.as_slice(), HexCase::Lower)
        }
        HashAlgo::Sha512 => {
            let digest = <sha2::Sha512 as sha2::Digest>::digest(bytes);
            hex_encode(digest.as_slice(), HexCase::Lower)
        }
        HashAlgo::Sha1 => {
            let digest = <sha1::Sha1 as sha1::Digest>::digest(bytes);
            hex_encode(digest.as_slice(), HexCase::Lower)
        }
        HashAlgo::Md5 => {
            let digest = <md5::Md5 as md5::Digest>::digest(bytes);
            hex_encode(digest.as_slice(), HexCase::Lower)
        }
        HashAlgo::Crc32 => {
            let checksum = crc32fast::hash(bytes);
            format!("{checksum:08x}")
        }
    }
}

/// Zero-dependency RFC 8259 JSON pretty-printer preserving key order and exact number literals.
///
/// # Errors
///
/// Returns [`TransformError::InvalidJson`] if `input` is not valid RFC 8259 JSON
/// or exceeds the nesting limit.
pub fn format_json(input: &str, indent_spaces: usize) -> Result<String, TransformError> {
    let mut formatter = JsonFormatter::new(input);
    let mut out = String::with_capacity(input.len() + input.len() / 2);
    formatter.format_document(&mut out, Some(indent_spaces))?;
    Ok(out)
}

/// Zero-dependency RFC 8259 JSON minifier preserving key order and exact number literals.
///
/// # Errors
///
/// Returns [`TransformError::InvalidJson`] if `input` is not valid RFC 8259 JSON
/// or exceeds the nesting limit.
pub fn minify_json(input: &str) -> Result<String, TransformError> {
    let mut formatter = JsonFormatter::new(input);
    let mut out = String::with_capacity(input.len());
    formatter.format_document(&mut out, None)?;
    Ok(out)
}

struct JsonFormatter<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonFormatter<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn format_document(
        &mut self,
        out: &mut String,
        indent: Option<usize>,
    ) -> Result<(), TransformError> {
        self.skip_ws();
        self.format_value(out, 0, indent)?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(TransformError::InvalidJson(format!(
                "unexpected trailing byte at offset {}",
                self.pos
            )));
        }
        Ok(())
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn push_indent(out: &mut String, depth: usize, indent_spaces: usize) {
        let count = depth.saturating_mul(indent_spaces);
        for _ in 0..count {
            out.push(' ');
        }
    }

    fn format_value(
        &mut self,
        out: &mut String,
        depth: usize,
        indent: Option<usize>,
    ) -> Result<(), TransformError> {
        if depth > MAX_JSON_DEPTH {
            return Err(TransformError::InvalidJson(format!(
                "nesting depth exceeded limit of {MAX_JSON_DEPTH}"
            )));
        }
        let Some(b) = self.peek() else {
            return Err(TransformError::InvalidJson(
                "unexpected end of JSON input".to_owned(),
            ));
        };
        match b {
            b'{' => self.format_object(out, depth, indent),
            b'[' => self.format_array(out, depth, indent),
            b'"' => self.format_string(out),
            b't' => self.expect_literal("true", out),
            b'f' => self.expect_literal("false", out),
            b'n' => self.expect_literal("null", out),
            b'-' | b'0'..=b'9' => self.format_number(out),
            other => Err(TransformError::InvalidJson(format!(
                "unexpected byte 0x{other:02X} at offset {}",
                self.pos
            ))),
        }
    }

    fn format_object(
        &mut self,
        out: &mut String,
        depth: usize,
        indent: Option<usize>,
    ) -> Result<(), TransformError> {
        self.pos += 1; // '{'
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            out.push_str("{}");
            return Ok(());
        }
        out.push('{');
        loop {
            if let Some(spaces) = indent {
                out.push('\n');
                Self::push_indent(out, depth + 1, spaces);
            }
            if self.peek() != Some(b'"') {
                return Err(TransformError::InvalidJson(format!(
                    "expected object key string at offset {}",
                    self.pos
                )));
            }
            self.format_string(out)?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(TransformError::InvalidJson(format!(
                    "expected ':' after object key at offset {}",
                    self.pos
                )));
            }
            self.pos += 1;
            if indent.is_some() {
                out.push_str(": ");
            } else {
                out.push(':');
            }
            self.skip_ws();
            self.format_value(out, depth + 1, indent)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    out.push(',');
                    self.skip_ws();
                }
                Some(b'}') => {
                    self.pos += 1;
                    if let Some(spaces) = indent {
                        out.push('\n');
                        Self::push_indent(out, depth, spaces);
                    }
                    out.push('}');
                    return Ok(());
                }
                _ => {
                    return Err(TransformError::InvalidJson(format!(
                        "expected ',' or '}}' in object at offset {}",
                        self.pos
                    )));
                }
            }
        }
    }

    fn format_array(
        &mut self,
        out: &mut String,
        depth: usize,
        indent: Option<usize>,
    ) -> Result<(), TransformError> {
        self.pos += 1; // '['
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            out.push_str("[]");
            return Ok(());
        }
        out.push('[');
        loop {
            if let Some(spaces) = indent {
                out.push('\n');
                Self::push_indent(out, depth + 1, spaces);
            }
            self.format_value(out, depth + 1, indent)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    out.push(',');
                    self.skip_ws();
                }
                Some(b']') => {
                    self.pos += 1;
                    if let Some(spaces) = indent {
                        out.push('\n');
                        Self::push_indent(out, depth, spaces);
                    }
                    out.push(']');
                    return Ok(());
                }
                _ => {
                    return Err(TransformError::InvalidJson(format!(
                        "expected ',' or ']' in array at offset {}",
                        self.pos
                    )));
                }
            }
        }
    }

    fn format_string(&mut self, out: &mut String) -> Result<(), TransformError> {
        let start = self.pos;
        self.pos += 1; // opening '"'
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    out.push_str(&self.src[start..self.pos]);
                    return Ok(());
                }
                b'\\' => {
                    self.pos += 1;
                    let Some(esc) = self.peek() else {
                        return Err(TransformError::InvalidJson(
                            "unterminated string escape".to_owned(),
                        ));
                    };
                    match esc {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                            self.pos += 1;
                        }
                        b'u' => {
                            self.pos += 1;
                            for _ in 0..4 {
                                let valid = self.peek().is_some_and(|h| hex_nibble(h).is_some());
                                if !valid {
                                    return Err(TransformError::InvalidJson(format!(
                                        "invalid \\uXXXX escape at offset {}",
                                        self.pos
                                    )));
                                }
                                self.pos += 1;
                            }
                        }
                        _ => {
                            return Err(TransformError::InvalidJson(format!(
                                "invalid string escape at offset {}",
                                self.pos
                            )));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(TransformError::InvalidJson(format!(
                        "unescaped control character in string at offset {}",
                        self.pos
                    )));
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(TransformError::InvalidJson(
            "unterminated JSON string".to_owned(),
        ))
    }

    fn format_number(&mut self, out: &mut String) -> Result<(), TransformError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(TransformError::InvalidJson(format!(
                    "invalid number at offset {}",
                    self.pos
                )));
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(TransformError::InvalidJson(format!(
                    "expected digit after decimal point at offset {}",
                    self.pos
                )));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(TransformError::InvalidJson(format!(
                    "expected digit in exponent at offset {}",
                    self.pos
                )));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        out.push_str(&self.src[start..self.pos]);
        Ok(())
    }

    fn expect_literal(&mut self, literal: &str, out: &mut String) -> Result<(), TransformError> {
        if self.src[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            out.push_str(literal);
            Ok(())
        } else {
            Err(TransformError::InvalidJson(format!(
                "expected '{literal}' at offset {}",
                self.pos
            )))
        }
    }
}
