//! Hex dump formatting, live byte-offset data inspector, and language byte-array exporter.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Byte order used when decoding multi-byte integers, floats, timestamps, and GUIDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Endianness {
    /// Least-significant byte first (x86/ARM default).
    #[default]
    Little,
    /// Most-significant byte first (network byte order).
    Big,
}

/// Number of bytes displayed per row in a hex dump.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BytesPerRow {
    /// 16 bytes per row (classic hex viewer layout).
    #[default]
    Sixteen,
    /// 24 bytes per row.
    TwentyFour,
    /// 32 bytes per row (wide monitor layout).
    ThirtyTwo,
}

impl BytesPerRow {
    /// Returns the numeric byte width (`16`, `24`, or `32`).
    #[must_use]
    pub const fn as_usize(self) -> usize {
        match self {
            Self::Sixteen => 16,
            Self::TwentyFour => 24,
            Self::ThirtyTwo => 32,
        }
    }
}

/// Target programming language for [`format_as_byte_array`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ByteArrayLang {
    /// Rust `const NAME: &[u8] = &[...];` declaration.
    Rust,
    /// C `const unsigned char NAME[] = { ... };` declaration.
    C,
    /// Python `NAME = bytes([...])` assignment.
    Python,
}

/// Single formatted row of a hex dump with aligned hex columns and ASCII gutter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HexRow {
    /// Byte offset of the first byte in this row.
    pub offset: usize,
    /// Space-separated uppercase hex bytes, padded to full row width.
    pub hex_bytes: String,
    /// Printable ASCII characters (`0x20..=0x7E`), with non-printable bytes shown as `'.'`.
    pub ascii_gutter: String,
    /// Actual number of data bytes represented in this row.
    pub byte_count: usize,
}

impl HexRow {
    /// Formats this row as a standard `OFFSET  HEX BYTES  |ASCII|` line.
    #[must_use]
    pub fn format_line(&self) -> String {
        format!(
            "{:08X}  {}  |{}|",
            self.offset, self.hex_bytes, self.ascii_gutter
        )
    }
}

/// Multi-type interpretation of raw bytes starting at a specific offset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataInspection {
    /// Byte offset where decoding began.
    pub offset: usize,
    /// Endianness applied to multi-byte fields.
    pub endianness: Endianness,
    /// Unsigned 8-bit integer (requires 1 byte).
    pub u8_val: Option<u8>,
    /// Signed 8-bit integer (requires 1 byte).
    pub i8_val: Option<i8>,
    /// Unsigned 16-bit integer (requires 2 bytes).
    pub u16_val: Option<u16>,
    /// Signed 16-bit integer (requires 2 bytes).
    pub i16_val: Option<i16>,
    /// Unsigned 32-bit integer (requires 4 bytes).
    pub u32_val: Option<u32>,
    /// Signed 32-bit integer (requires 4 bytes).
    pub i32_val: Option<i32>,
    /// Unsigned 64-bit integer (requires 8 bytes).
    pub u64_val: Option<u64>,
    /// Signed 64-bit integer (requires 8 bytes).
    pub i64_val: Option<i64>,
    /// IEEE 754 32-bit float (requires 4 bytes).
    pub f32_val: Option<f32>,
    /// IEEE 754 64-bit float (requires 8 bytes).
    pub f64_val: Option<f64>,
    /// 8-bit binary representation of the byte at `offset` (e.g. `"01001000"`).
    pub binary_bits: Option<String>,
    /// First valid UTF-8 scalar value starting at `offset` (1–4 bytes).
    pub utf8_char: Option<char>,
    /// ISO-8601 UTC timestamp decoded from `i64` (years 0001–9999) or fallback `i32`.
    pub unix_timestamp: Option<String>,
    /// 128-bit GUID/UUID formatted in Microsoft mixed-endian (Little) or RFC 4122 (Big) layout.
    pub guid: Option<String>,
}

/// Formats `bytes` into structured [`HexRow`] entries using `bytes_per_row` columns.
#[must_use]
pub fn format_hex_rows(
    bytes: &[u8],
    base_offset: usize,
    bytes_per_row: BytesPerRow,
) -> Vec<HexRow> {
    let width = bytes_per_row.as_usize();
    let mut rows = Vec::with_capacity(bytes.len().div_ceil(width));

    for (chunk_idx, chunk) in bytes.chunks(width).enumerate() {
        let mut hex_bytes = String::with_capacity(width * 3);
        let mut ascii_gutter = String::with_capacity(chunk.len());

        for col in 0..width {
            if col > 0 {
                hex_bytes.push(' ');
                if col % 8 == 0 {
                    hex_bytes.push(' ');
                }
            }
            if let Some(&b) = chunk.get(col) {
                let _ = write!(hex_bytes, "{b:02X}");
                let printable = if (0x20..=0x7E).contains(&b) {
                    char::from(b)
                } else {
                    '.'
                };
                ascii_gutter.push(printable);
            } else {
                hex_bytes.push_str("  ");
            }
        }

        rows.push(HexRow {
            offset: base_offset.saturating_add(chunk_idx.saturating_mul(width)),
            hex_bytes,
            ascii_gutter,
            byte_count: chunk.len(),
        });
    }

    rows
}

/// Formats `bytes` as a complete multi-line hex dump string.
#[must_use]
pub fn format_hex_dump(bytes: &[u8], base_offset: usize, bytes_per_row: BytesPerRow) -> String {
    format_hex_rows(bytes, base_offset, bytes_per_row)
        .iter()
        .map(HexRow::format_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Decodes primitive integer, floating-point, bit, UTF-8, timestamp, and GUID values at `offset`.
///
/// Any field requiring more bytes than remain from `offset` to `bytes.len()` is
/// returned as `None`. Out-of-bounds offsets yield an all-`None` inspection.
#[must_use]
pub fn inspect_bytes(bytes: &[u8], offset: usize, endianness: Endianness) -> DataInspection {
    let slice = bytes.get(offset..).unwrap_or(&[]);

    let u8_val = slice.first().copied();
    let i8_val = u8_val.map(|b| i8::from_ne_bytes([b]));
    let binary_bits = u8_val.map(|b| format!("{b:08b}"));

    let pair: Option<[u8; 2]> = slice.get(..2).and_then(|s| s.try_into().ok());
    let u16_val = pair.map(|arr| match endianness {
        Endianness::Little => u16::from_le_bytes(arr),
        Endianness::Big => u16::from_be_bytes(arr),
    });
    let i16_val = pair.map(|arr| match endianness {
        Endianness::Little => i16::from_le_bytes(arr),
        Endianness::Big => i16::from_be_bytes(arr),
    });

    let quad: Option<[u8; 4]> = slice.get(..4).and_then(|s| s.try_into().ok());
    let u32_val = quad.map(|arr| match endianness {
        Endianness::Little => u32::from_le_bytes(arr),
        Endianness::Big => u32::from_be_bytes(arr),
    });
    let i32_val = quad.map(|arr| match endianness {
        Endianness::Little => i32::from_le_bytes(arr),
        Endianness::Big => i32::from_be_bytes(arr),
    });
    let f32_val = quad.map(|arr| match endianness {
        Endianness::Little => f32::from_le_bytes(arr),
        Endianness::Big => f32::from_be_bytes(arr),
    });

    let oct: Option<[u8; 8]> = slice.get(..8).and_then(|s| s.try_into().ok());
    let u64_val = oct.map(|arr| match endianness {
        Endianness::Little => u64::from_le_bytes(arr),
        Endianness::Big => u64::from_be_bytes(arr),
    });
    let i64_val = oct.map(|arr| match endianness {
        Endianness::Little => i64::from_le_bytes(arr),
        Endianness::Big => i64::from_be_bytes(arr),
    });
    let f64_val = oct.map(|arr| match endianness {
        Endianness::Little => f64::from_le_bytes(arr),
        Endianness::Big => f64::from_be_bytes(arr),
    });

    let utf8_char = decode_first_utf8_char(slice);

    let unix_timestamp = i64_val
        .and_then(format_unix_timestamp_utc)
        .or_else(|| i32_val.and_then(|v| format_unix_timestamp_utc(i64::from(v))));

    let guid = slice
        .get(..16)
        .and_then(|s| <[u8; 16]>::try_from(s).ok())
        .map(|arr| format_guid(arr, endianness));

    DataInspection {
        offset,
        endianness,
        u8_val,
        i8_val,
        u16_val,
        i16_val,
        u32_val,
        i32_val,
        u64_val,
        i64_val,
        f32_val,
        f64_val,
        binary_bits,
        utf8_char,
        unix_timestamp,
        guid,
    }
}

fn decode_first_utf8_char(slice: &[u8]) -> Option<char> {
    let max_len = slice.len().min(4);
    for len in 1..=max_len {
        if let Ok(text) = std::str::from_utf8(&slice[..len]) {
            return text.chars().next();
        }
    }
    None
}

/// Formats a Unix timestamp in seconds (years `0001..=9999`) as ISO-8601 UTC.
fn format_unix_timestamp_utc(unix_secs: i64) -> Option<String> {
    // Valid Gregorian range: 0001-01-01T00:00:00Z ..= 9999-12-31T23:59:59Z
    const MIN_SECS: i64 = -62_135_596_800;
    const MAX_SECS: i64 = 253_402_300_799;
    if !(MIN_SECS..=MAX_SECS).contains(&unix_secs) {
        return None;
    }

    let days = unix_secs.div_euclid(86_400);
    let sec_of_day = unix_secs.rem_euclid(86_400);
    let hour = sec_of_day / 3_600;
    let minute = (sec_of_day % 3_600) / 60;
    let second = sec_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = u64::try_from(z - era * 146_097).ok()?;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).ok()? + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

fn format_guid(bytes: [u8; 16], endianness: Endianness) -> String {
    let d1 = match endianness {
        Endianness::Little => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        Endianness::Big => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
    };
    let d2 = match endianness {
        Endianness::Little => u16::from_le_bytes([bytes[4], bytes[5]]),
        Endianness::Big => u16::from_be_bytes([bytes[4], bytes[5]]),
    };
    let d3 = match endianness {
        Endianness::Little => u16::from_le_bytes([bytes[6], bytes[7]]),
        Endianness::Big => u16::from_be_bytes([bytes[6], bytes[7]]),
    };
    format!(
        "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// Formats `bytes` as a copy-pasteable byte-array literal in Rust, C, or Python.
#[must_use]
pub fn format_as_byte_array(bytes: &[u8], name: &str, lang: ByteArrayLang) -> String {
    let ident = if name.is_empty() { "DATA" } else { name };
    let hex_items: Vec<String> = bytes.iter().map(|b| format!("0x{b:02X}")).collect();
    let body = hex_items.join(", ");

    match lang {
        ByteArrayLang::Rust => format!("const {ident}: &[u8] = &[{body}];"),
        ByteArrayLang::C => {
            if body.is_empty() {
                format!("const unsigned char {ident}[] = {{}};")
            } else {
                format!("const unsigned char {ident}[] = {{ {body} }};")
            }
        }
        ByteArrayLang::Python => format!("{ident} = bytes([{body}])"),
    }
}
